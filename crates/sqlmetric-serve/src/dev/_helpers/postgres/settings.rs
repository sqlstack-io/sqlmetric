//! `ServerSettings`: answers `SET` for the settings a connection keeps and `SHOW` for the settings drivers read, as PostgreSQL 17.12 would. Its handling of `SET`, and of `SHOW` beyond `SHOW_SETTINGS` and the time zone, is adapted from datafusion-postgres 0.19's settings hook.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use pgwire::api::auth::DefaultServerParameterProvider;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::api::{ClientInfo, Type};
use pgwire::error::PgWireResult;
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::startup::ParameterStatus;
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::{SessionStatement, SettingWord};

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{
    CATALOGS_COLUMN, CATALOGS_SETTING, DATABASE, DATESTYLE_SETTING, DEFAULT_SEARCH_PATH,
    INTERVAL_STYLE_SETTING, ISO_DATE_STYLE, PARAMETER_SETTINGS, POSTGRES_INTERVAL_STYLE,
    SEARCH_PATH_SETTING, SHOW_SETTINGS, STARTUP_SETTING_PREFIX, STATEMENT_TIMEOUT_METADATA,
    STATEMENT_TIMEOUT_SETTING, STATEMENT_TIMEOUT_UNITS, TIME_ZONE, TIME_ZONE_COLUMN,
    TIME_ZONE_METADATA, TIME_ZONE_NAMES, TIME_ZONE_SETTING, UNSUPPORTED_SHOW_COLUMN,
};
use crate::dev::models::{Assignment, SetValue};

/// Answers `SET`, `RESET` and `SHOW`.
pub(crate) struct ServerSettings;

/// The column and value `SHOW` answers for the setting named by `names`, its words in lower case: each in `SHOW_SETTINGS`; the time zone, the one the client set, else Etc/UTC, as the startup parameter says, where `SET TIME ZONE DEFAULT` and `LOCAL` mean Etc/UTC too; and the catalog, the one database dev serves, and the `statement_timeout`. Any other setting is the one the client set or pgwire's default, else an empty `unsupported_show_statement`.
fn shown_setting(names: &[String], client: &(dyn ClientInfo + Send + Sync)) -> (String, String) {
    let asked: String = names.join(" ");
    if TIME_ZONE_NAMES.contains(&asked.as_str()) {
        return (TIME_ZONE_COLUMN.to_owned(), session_zone(client.metadata()));
    }
    if let Some((_, column, value)) = SHOW_SETTINGS.iter().find(|(name, _, _)| *name == asked) {
        return ((*column).to_owned(), (*value).to_owned());
    }
    if asked == CATALOGS_SETTING {
        return (CATALOGS_COLUMN.to_owned(), DATABASE.to_owned());
    }
    if asked == STATEMENT_TIMEOUT_SETTING {
        let timeout: String = match client
            .metadata()
            .get(STATEMENT_TIMEOUT_METADATA)
            .map(|milliseconds| milliseconds.parse::<u64>())
        {
            Some(Ok(milliseconds)) => format!("{milliseconds}ms"),
            _ => "0".to_owned(),
        };
        return (asked, timeout);
    }
    let first: String = names.first().cloned().unwrap_or_default();
    match client
        .metadata()
        .get(&first)
        .cloned()
        .or_else(|| default_setting(&first))
    {
        Some(value) => (first, value),
        None => (UNSUPPORTED_SHOW_COLUMN.to_owned(), String::new()),
    }
}

/// The time zone a connection with `metadata` is in: the one it set, else Etc/UTC, as the startup parameter says, where `DEFAULT` and `LOCAL` mean Etc/UTC too.
fn session_zone(metadata: &HashMap<String, String>) -> String {
    metadata
        .get(TIME_ZONE_METADATA)
        .filter(|zone| !zone.eq_ignore_ascii_case("default") && !zone.eq_ignore_ascii_case("local"))
        .map_or_else(|| TIME_ZONE.to_owned(), String::clone)
}

/// What `current_setting(name)` answers on a connection with `metadata`, as `SHOW` answers it: a setting of `SHOW_SETTINGS` by its name, the time zone, and a setting the connection keeps, the one it set, else pgwire's default; none for another name.
pub(crate) fn current_setting_value(
    name: &str,
    metadata: &HashMap<String, String>,
) -> Option<String> {
    let name: String = name.to_ascii_lowercase();
    if let Some((_, _, value)) = SHOW_SETTINGS
        .iter()
        .find(|(_, setting, _)| *setting == name)
    {
        return Some((*value).to_owned());
    }
    if name == TIME_ZONE_METADATA {
        return Some(session_zone(metadata));
    }
    let default: String = default_setting(&name)?;
    Some(metadata.get(&name).cloned().unwrap_or(default))
}

/// The default of the setting `name`, of those a connection may set: pgwire's, but PostgreSQL 17's `search_path`, whose `"$user"` names no schema of dev's.
fn default_setting(name: &str) -> Option<String> {
    let format: FormatOptions = FormatOptions::default();
    let server: DefaultServerParameterProvider = DefaultServerParameterProvider::default();
    match name {
        "bytea_output" => Some(format.bytea_output),
        "datestyle" => Some(format.date_style),
        "intervalstyle" => Some(format.interval_style),
        "extra_float_digits" => Some(format.extra_float_digits.to_string()),
        "application_name" => Some(server.application_name.unwrap_or_default()),
        "search_path" => Some(DEFAULT_SEARCH_PATH.to_owned()),
        _ => None,
    }
}

/// One text row holding `value` under `column`.
fn answer((column, value): (String, String)) -> PgWireResult<Response> {
    let fields: Arc<Vec<FieldInfo>> = Arc::new(shown_fields(column));
    let mut encoder: DataRowEncoder = DataRowEncoder::new(Arc::clone(&fields));
    encoder.encode_field(&Some(value))?;
    let row = encoder.take_row();
    Ok(Response::Query(QueryResponse::new(
        fields,
        Box::pin(futures::stream::iter([Ok(row)])),
    )))
}

/// The milliseconds `text`, a `statement_timeout` as a client sets it, says: a number, of milliseconds unless it ends in one of `STATEMENT_TIMEOUT_UNITS`; none for 0, which turns it off, and for a value that is no number.
fn timeout_milliseconds(text: &str) -> Option<u64> {
    let mut number: &str = text;
    let mut scale: u64 = 1;
    for (suffix, milliseconds) in STATEMENT_TIMEOUT_UNITS {
        if let Some(count) = text.strip_suffix(suffix) {
            (number, scale) = (count, milliseconds);
            break;
        }
    }
    match number.parse::<u64>() {
        Ok(0) | Err(_) => None,
        Ok(count) => Some(count.saturating_mul(scale)),
    }
}

/// What a `SET` of the setting `name`, in lower case, to `value` does to the connection: a `statement_timeout`, a setting of `PARAMETER_SETTINGS` or the time zone is kept for it, or cleared by `DEFAULT`, and the last two reported back to the client as PostgreSQL reports them; a `SET` of any other setting is answered without effect, as dev reads none of them.
fn set_assignment(name: &str, value: SetValue) -> Assignment {
    if name == STATEMENT_TIMEOUT_SETTING {
        let milliseconds: Option<u64> = match value {
            SetValue::Text(text) => timeout_milliseconds(&text),
            SetValue::Default => None,
        };
        return Assignment {
            kept: Some((
                STATEMENT_TIMEOUT_METADATA.to_owned(),
                milliseconds.map(|milliseconds| milliseconds.to_string()),
            )),
            reported: None,
        };
    }
    if name == TIME_ZONE_SETTING {
        return match value {
            SetValue::Default => zone_reset(),
            SetValue::Text(zone) => zone_assignment(zone),
        };
    }
    let Some(reported) = reported_name(name) else {
        return Assignment::default();
    };
    match value {
        SetValue::Default => reset(name.to_owned(), reported),
        SetValue::Text(value) => {
            let value: String = if name == DATESTYLE_SETTING {
                value.to_uppercase()
            } else {
                value
            };
            Assignment {
                kept: Some((name.to_owned(), Some(value.clone()))),
                reported: Some((reported.to_owned(), value)),
            }
        }
    }
}

/// What a `RESET` of the setting `name`, in lower case, does to the connection: a setting `set_assignment` keeps is cleared, and reported back as its default; any other is answered without effect.
fn reset_assignment(name: &str) -> Assignment {
    if name == STATEMENT_TIMEOUT_SETTING {
        Assignment {
            kept: Some((STATEMENT_TIMEOUT_METADATA.to_owned(), None)),
            reported: None,
        }
    } else if name == TIME_ZONE_SETTING {
        zone_reset()
    } else {
        match reported_name(name) {
            Some(reported) => reset(name.to_owned(), reported),
            None => Assignment::default(),
        }
    }
}

/// The value `words`, a `SET`'s list as SQLBabel reads it, give the setting `name`, as PostgreSQL 17 shows it: `DEFAULT` for none, else each word's text joined by `, `, each string of a list setting that quotes its names, as `search_path` does, as `quote_identifier` writes it.
fn word_value(name: &str, words: Option<&[SettingWord]>) -> SetValue {
    let Some(words) = words else {
        return SetValue::Default;
    };
    let quotes_names: bool = name == SEARCH_PATH_SETTING;
    let texts: Vec<String> = words
        .iter()
        .map(|word: &SettingWord| match word {
            SettingWord::Text(text) if quotes_names => quote_identifier(text),
            SettingWord::Text(text) | SettingWord::Number(text) => text.clone(),
        })
        .collect();
    SetValue::Text(texts.join(", "))
}

/// The time zone `zone` kept for the connection and reported back as its `TimeZone`, by `SET TIME ZONE` or `SET timezone`.
fn zone_assignment(zone: String) -> Assignment {
    Assignment {
        kept: Some((TIME_ZONE_METADATA.to_owned(), Some(zone.clone()))),
        reported: Some((TIME_ZONE_COLUMN.to_owned(), zone)),
    }
}

/// The time zone cleared by `RESET` or `DEFAULT`, reported back as the default.
fn zone_reset() -> Assignment {
    Assignment {
        kept: Some((TIME_ZONE_METADATA.to_owned(), None)),
        reported: Some((TIME_ZONE_COLUMN.to_owned(), TIME_ZONE.to_owned())),
    }
}

/// The session's `setting`, a lowercase name, as set by `SET` or else sent on connecting, without its quotes.
pub(crate) fn session_setting<'a>(
    metadata: &'a HashMap<String, String>,
    setting: &str,
) -> Option<&'a str> {
    let value: &String = metadata.get(setting).or_else(|| {
        metadata
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(setting))
            .map(|(_, value)| value)
    })?;
    Some(value.trim_matches('\'').trim_matches('"'))
}

/// The session's `DateStyle` or `IntervalStyle` when it is not the ISO or `postgres` style, the only ones dev writes a `timestamp`, `time` or `interval` cast to text in.
pub(crate) fn non_iso_text_style(metadata: &HashMap<String, String>) -> Option<String> {
    let date: Option<&str> = session_setting(metadata, DATESTYLE_SETTING)
        .filter(|style| !style.to_ascii_uppercase().starts_with(ISO_DATE_STYLE));
    let interval: Option<&str> = session_setting(metadata, INTERVAL_STYLE_SETTING)
        .filter(|style| !style.eq_ignore_ascii_case(POSTGRES_INTERVAL_STYLE));
    date.map(|style| format!("DateStyle is {style}"))
        .or_else(|| interval.map(|style| format!("IntervalStyle is {style}")))
}

/// `assignment` with a setting it clears restored instead to the value the client gave it on connecting, kept apart under `STARTUP_SETTING_PREFIX` (`DevStartup`), as PostgreSQL's `RESET` restores a session's default, and reported back with that value.
fn restored(assignment: Assignment, metadata: &HashMap<String, String>) -> Assignment {
    let Some((key, None)) = &assignment.kept else {
        return assignment;
    };
    let Some(startup) = metadata.get(&format!("{STARTUP_SETTING_PREFIX}{key}")) else {
        return assignment;
    };
    Assignment {
        kept: Some((key.clone(), Some(startup.clone()))),
        reported: assignment.reported.map(|(name, _)| (name, startup.clone())),
    }
}

/// The name PostgreSQL reports the setting `name` of `PARAMETER_SETTINGS` back to the client by.
fn reported_name(name: &str) -> Option<&'static str> {
    PARAMETER_SETTINGS
        .iter()
        .find(|(setting, _)| *setting == name)
        .map(|(_, reported)| *reported)
}

/// The setting `name` cleared, reported back by `reported` as its default.
fn reset(name: String, reported: &str) -> Assignment {
    let default: String = default_setting(&name).unwrap_or_default();
    Assignment {
        kept: Some((name, None)),
        reported: Some((reported.to_owned(), default)),
    }
}

/// The answer to a `SET` or `RESET`, tagged `tag`, that does `assignment` to `client`'s connection: the setting kept or cleared, restored to its value on connecting where cleared (`restored`), and reported back to the client when PostgreSQL reports it.
async fn applied(
    assignment: Assignment,
    tag: &str,
    client: &mut dyn HookClient,
) -> PgWireResult<Response> {
    let Assignment { kept, reported } = restored(assignment, client.metadata());
    match kept {
        Some((key, Some(value))) => client.metadata_mut().insert(key, value),
        Some((key, None)) => client.metadata_mut().remove(&key),
        None => None,
    };
    if let Some((name, value)) = reported {
        client
            .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                name, value,
            )))
            .await?;
    }
    Ok(Response::Execution(Tag::new(tag)))
}

/// The one text column, `column`, a `SHOW` answers, as the client is told of it before it runs.
pub(crate) fn shown_fields(column: String) -> Vec<FieldInfo> {
    vec![FieldInfo::new(
        column,
        None,
        None,
        Type::TEXT,
        FieldFormat::Text,
    )]
}

/// The column `SHOW` of the setting `name`, in lower case, answers under, for a connection `client`, as `shown_setting` names it.
pub(crate) fn shown_column(name: &str, client: &(dyn ClientInfo + Send + Sync)) -> String {
    shown_setting(&[name.to_owned()], client).0
}

#[async_trait]
impl QueryHook for ServerSettings {
    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        _sql: &str,
        _params: Option<&[Option<String>]>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        Some(match statement {
            SessionStatement::Show { name } => {
                answer(shown_setting(std::slice::from_ref(name), &*client))
            }
            SessionStatement::Set { name, value } => {
                let value: SetValue = word_value(name, value.as_deref());
                applied(set_assignment(name, value), "SET", client).await
            }
            SessionStatement::Reset { name } => {
                applied(reset_assignment(name), "RESET", client).await
            }
            _ => return None,
        })
    }
}
