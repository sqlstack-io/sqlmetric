//! `ServerSettings`: answers `SET` for the settings a connection keeps and `SHOW` for the settings drivers read, as PostgreSQL 17.12 would. Its handling of `SET`, and of `SHOW` beyond `SHOW_SETTINGS` and the time zone, is adapted from datafusion-postgres 0.19's settings hook.

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use pgwire::api::auth::DefaultServerParameterProvider;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::api::{ClientInfo, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::startup::ParameterStatus;
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::values::models::Zone;
use sqlmetric_engine::{SessionStatement, SettingWord, time_zone_setting};

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::_helpers::postgres::setting_frames;
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{
    CATALOGS_COLUMN, CATALOGS_SETTING, DATABASE, DATE_ORDERS, DATE_STYLES, DATESTYLE_PARAMETER,
    DATESTYLE_SETTING, DAY_FIRST_ORDER, DECIMAL_RADIX, DEFAULT_DATE_STYLE, DEFAULT_SEARCH_PATH,
    DEFAULT_WORD, EURO_PREFIX, FATAL, GERMAN_DATE_STYLE, HEX_PREFIX, HEX_RADIX, INTEGER_RANGE_HINT,
    INTERVAL_STYLE_SETTING, INVALID_PARAMETER_VALUE, ISO_DATE_STYLE, LONG_SETTING_PREFIX,
    MAX_STATEMENT_TIMEOUT, MILLISECOND_SCALE, MIN_STATEMENT_TIMEOUT, MONTH_FIRST_ORDER,
    NO_ACTIVE_TRANSACTION, NONEURO_PREFIX, OCTAL_RADIX, OPTIONS_PARAMETER, PARAMETER_SETTINGS,
    POSTGRES_INTERVAL_STYLE, SEARCH_PATH_SETTING, SET_LOCAL_OUTSIDE_BLOCK, SETTING_SWITCH,
    SHORT_SWITCH_NAMED, SHOW_SETTINGS, SHOW_TAG, STARTUP_SETTING_PREFIX,
    STATEMENT_TIMEOUT_METADATA, STATEMENT_TIMEOUT_SETTING, STATEMENT_TIMEOUT_UNITS, SYNTAX_ERROR,
    TIME_UNITS_HINT, TIME_ZONE, TIME_ZONE_COLUMN, TIME_ZONE_METADATA, TIME_ZONE_NAMES,
    TIME_ZONE_SETTING, UNSUPPORTED_SHOW_COLUMN, VERTICAL_TAB,
};
use crate::dev::models::{Assignment, SetValue, SettingRefusal};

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
        let timeout: String = shown_statement_timeout(client.metadata());
        return (asked, timeout);
    }
    let first: String = names.first().cloned().unwrap_or_default();
    match client
        .metadata()
        .get(&first)
        .cloned()
        .or_else(|| default_setting(&first))
    {
        Some(value) if first == DATESTYLE_SETTING => {
            (DATESTYLE_PARAMETER.to_owned(), shown_date_style(value))
        }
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

/// What `current_setting(name)` answers on a connection with `metadata`, as `SHOW` answers it: a setting of `SHOW_SETTINGS` by its name, the time zone, the `statement_timeout`, and a setting the connection keeps, the one it set, else pgwire's default; none for another name.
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
    if name == STATEMENT_TIMEOUT_SETTING {
        return Some(shown_statement_timeout(metadata));
    }
    let default: String = default_setting(&name)?;
    let value: String = metadata.get(&name).cloned().unwrap_or(default);
    Some(match name == DATESTYLE_SETTING {
        true => shown_date_style(value),
        false => value,
    })
}

/// The `statement_timeout` of a connection with `metadata`, as `SHOW` writes it: in the largest unit dividing it (`shown_timeout`), else `0`, none set.
fn shown_statement_timeout(metadata: &HashMap<String, String>) -> String {
    match metadata
        .get(STATEMENT_TIMEOUT_METADATA)
        .map(|milliseconds| milliseconds.parse::<u64>())
    {
        Some(Ok(milliseconds)) => shown_timeout(milliseconds),
        _ => "0".to_owned(),
    }
}

/// The default of the setting `name`, of those a connection may set: pgwire's, but PostgreSQL 17's `search_path`, whose `"$user"` names no schema of dev's.
fn default_setting(name: &str) -> Option<String> {
    let format: FormatOptions = FormatOptions::default();
    let server: DefaultServerParameterProvider = DefaultServerParameterProvider::default();
    match name {
        "bytea_output" => Some(format.bytea_output),
        "datestyle" => Some(DEFAULT_DATE_STYLE.to_owned()),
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
    let mut response: QueryResponse =
        QueryResponse::new(fields, Box::pin(futures::stream::iter([Ok(row)])));
    response.set_command_tag(SHOW_TAG);
    Ok(Response::Query(response))
}

/// The milliseconds `text`, a `statement_timeout` as a client sets it, says, as PostgreSQL's `parse_int` reads it: a number, of milliseconds unless a unit of `STATEMENT_TIMEOUT_UNITS` follows it, after spaces or none, rounded to a whole one, half to even; none for 0, which turns it off. A value that is no number, a unit PostgreSQL does not read, and a value past 2147483647 milliseconds or below 0 are refused as it refuses them.
fn timeout_milliseconds(text: &str) -> Result<Option<u64>, SettingRefusal> {
    let invalid = |hint: Option<&str>| SettingRefusal {
        message: format!("invalid value for parameter \"{STATEMENT_TIMEOUT_SETTING}\": \"{text}\""),
        detail: None,
        hint: hint.map(str::to_owned),
    };
    let fraction_follows = |rest: &str| matches!(rest.chars().next(), Some('.' | 'e' | 'E'));
    let (count, rest): (f64, &str) = match integer_prefix(text) {
        Some((Some(count), end)) if !fraction_follows(&text[end..]) => (count, &text[end..]),
        Some(_) => float_prefix(text).ok_or_else(|| invalid(None))?,
        None if fraction_follows(text) => float_prefix(text).ok_or_else(|| invalid(None))?,
        None => return Err(invalid(None)),
    };
    let scale: f64 = match rest.trim_matches(c_space) {
        "" => 1.0,
        unit => STATEMENT_TIMEOUT_UNITS
            .iter()
            .find(|(name, _)| *name == unit)
            .map(|(_, scale)| *scale)
            .ok_or_else(|| invalid(Some(TIME_UNITS_HINT)))?,
    };
    let milliseconds: f64 = (count * scale).round_ties_even();
    if !(-MAX_STATEMENT_TIMEOUT - 1.0..=MAX_STATEMENT_TIMEOUT).contains(&milliseconds) {
        return Err(invalid(Some(INTEGER_RANGE_HINT)));
    }
    if milliseconds < MIN_STATEMENT_TIMEOUT {
        return Err(SettingRefusal {
            message: format!(
                "{milliseconds} ms is outside the valid range for parameter \"{STATEMENT_TIMEOUT_SETTING}\" ({MIN_STATEMENT_TIMEOUT} ms .. {MAX_STATEMENT_TIMEOUT} ms)"
            ),
            detail: None,
            hint: None,
        });
    }
    Ok(Some(milliseconds as u64).filter(|milliseconds| *milliseconds > 0))
}

/// Whether C's `isspace` reads `c` as a space: ASCII spaces and the vertical tab only.
fn c_space(c: char) -> bool {
    c.is_ascii_whitespace() || c == VERTICAL_TAB
}

/// The integer `text` starts with, as C's `strtol` reads it in base 0 after spaces: a sign, then hex after `0x`, octal after another `0`, else decimal; with where it ends, its value none when it overflows a 64-bit integer, as `strtol`'s `ERANGE`. None when no digit follows.
fn integer_prefix(text: &str) -> Option<(Option<f64>, usize)> {
    let start: usize = text.len() - text.trim_start_matches(c_space).len();
    let signed: &str = &text[start..];
    let sign: usize = usize::from(signed.starts_with(['+', '-']));
    let unsigned: &str = &signed[sign..];
    let hex: bool = unsigned
        .get(..HEX_PREFIX.len())
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case(HEX_PREFIX))
        && unsigned[HEX_PREFIX.len()..].starts_with(|c: char| c.is_ascii_hexdigit());
    let (radix, skipped): (u32, usize) = match (hex, unsigned.starts_with('0')) {
        (true, _) => (HEX_RADIX, HEX_PREFIX.len()),
        (false, true) => (OCTAL_RADIX, 0),
        (false, false) => (DECIMAL_RADIX, 0),
    };
    let digits: &str = &unsigned[skipped..];
    let length: usize = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    if length == 0 {
        return None;
    }
    let value: Option<f64> = match i64::from_str_radix(&digits[..length], radix) {
        Ok(magnitude) if signed.starts_with('-') => Some(-(magnitude as f64)),
        Ok(magnitude) => Some(magnitude as f64),
        Err(_overflow) => None,
    };
    Some((value, start + sign + skipped + length))
}

/// The decimal number `text` starts with, as C's `strtod` reads one after spaces: a sign, digits with a point among or before them, and an exponent; with the text after it. None when no digit is read.
fn float_prefix(text: &str) -> Option<(f64, &str)> {
    let start: usize = text.len() - text.trim_start_matches(c_space).len();
    let bytes: &[u8] = text.as_bytes();
    let digits_from = |from: usize| -> usize {
        bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut end: usize = start + usize::from(matches!(bytes.get(start), Some(b'+' | b'-')));
    let whole: usize = digits_from(end);
    end += whole;
    let mut fraction: usize = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits_from(end + 1);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        let sign: usize = usize::from(matches!(bytes.get(end + 1), Some(b'+' | b'-')));
        let exponent: usize = digits_from(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    match text[start..end].parse::<f64>() {
        Ok(value) => Some((value, &text[end..])),
        Err(_unread) => None,
    }
}

/// A `statement_timeout` of `milliseconds` as `SHOW` writes it: in the largest unit of `STATEMENT_TIMEOUT_UNITS` that divides it, as PostgreSQL's `convert_int_from_base_unit` chooses it; 0 alone.
fn shown_timeout(milliseconds: u64) -> String {
    let (count, unit): (u64, &str) = STATEMENT_TIMEOUT_UNITS
        .iter()
        .rev()
        .filter(|(_, scale)| *scale >= MILLISECOND_SCALE)
        .map(|(unit, scale)| (*scale as u64, *unit))
        .find(|(scale, _)| milliseconds.is_multiple_of(*scale))
        .map_or((milliseconds, "ms"), |(scale, unit)| {
            (milliseconds / scale, unit)
        });
    match count {
        0 => "0".to_owned(),
        count => format!("{count}{unit}"),
    }
}

/// `text`, a `DateStyle` as a client sets it, as PostgreSQL's `check_datestyle` reads it against `current`, the session's: the output style and field order it names, each kept from `current` unless `text` names one, `DEFAULT` naming those of `DEFAULT_DATE_STYLE`, and `german` ordering fields day first unless `text` orders them; a word of neither kind, and two styles or two orders that differ, refused as PostgreSQL refuses them.
pub(crate) fn date_style(
    text: &str,
    (current, default): (&str, &str),
) -> Result<String, SettingRefusal> {
    let refused = |detail: String| SettingRefusal {
        message: format!("invalid value for parameter \"DateStyle\": \"{text}\""),
        detail: Some(detail),
        hint: None,
    };
    let parts = |style: &str| -> (String, String) {
        let (output, order) = style.split_once(',').unwrap_or((style, ""));
        (output.trim().to_owned(), order.trim().to_owned())
    };
    let (mut output, mut order): (String, String) = parts(current);
    let (mut has_output, mut has_order, mut conflicting) = (false, false, false);
    for word in text.split(',').map(|word| word.trim().to_ascii_lowercase()) {
        if let Some((_, shown)) = DATE_STYLES.iter().find(|(name, _)| *name == word) {
            conflicting |= has_output && output != *shown;
            (output, has_output) = ((*shown).to_owned(), true);
            if word == GERMAN_DATE_STYLE && !has_order {
                order = DAY_FIRST_ORDER.to_owned();
            }
        } else if let Some(shown) = date_order(&word) {
            conflicting |= has_order && order != *shown;
            (order, has_order) = ((*shown).to_owned(), true);
        } else if word == DEFAULT_WORD {
            let (default_output, default_order) = parts(default);
            if !has_output {
                output = default_output;
            }
            if !has_order {
                order = default_order;
            }
        } else {
            return Err(refused(format!("Unrecognized key word: \"{word}\".")));
        }
    }
    match conflicting {
        true => Err(refused(
            "Conflicting \"datestyle\" specifications.".to_owned(),
        )),
        false => Ok(format!("{output}, {order}")),
    }
}

/// The field order the `DateStyle` word `word`, in lower case, names, as `check_datestyle` reads it: a word of `DATE_ORDERS`, or one starting `noneuro` for month first or `euro` for day first.
fn date_order(word: &str) -> Option<&'static str> {
    DATE_ORDERS
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, shown)| *shown)
        .or_else(|| {
            word.starts_with(NONEURO_PREFIX)
                .then_some(MONTH_FIRST_ORDER)
        })
        .or_else(|| word.starts_with(EURO_PREFIX).then_some(DAY_FIRST_ORDER))
}

/// `value`, the session's `DateStyle` as it keeps it, as PostgreSQL shows it (`date_style`), a value it would refuse shown as kept.
fn shown_date_style(value: String) -> String {
    date_style(&value, (DEFAULT_DATE_STYLE, DEFAULT_DATE_STYLE)).unwrap_or(value)
}

/// PostgreSQL's `refusal` of a setting's value as `severity`, `ERROR` for a `SET` and `FATAL` for a startup option, with SQLSTATE `code`.
pub(crate) fn refusal_error(refusal: SettingRefusal, severity: &str, code: &str) -> PgWireError {
    let mut error: ErrorInfo =
        ErrorInfo::new(severity.to_owned(), code.to_owned(), refusal.message);
    error.detail = refusal.detail;
    error.hint = refusal.hint;
    PgWireError::UserError(Box::new(error))
}

/// What a `SET` of the setting `name`, in lower case, to `value` does to the connection: a `statement_timeout`, a setting of `PARAMETER_SETTINGS` or the time zone is kept for it, or cleared by `DEFAULT`, and the last two reported back to the client as PostgreSQL reports them; a `SET` of any other setting is answered without effect, as dev reads none of them.
fn set_assignment(
    name: &str,
    value: SetValue,
    metadata: &HashMap<String, String>,
) -> Result<Assignment, SettingRefusal> {
    if name == STATEMENT_TIMEOUT_SETTING {
        let milliseconds: Option<u64> = match value {
            SetValue::Text(text) => timeout_milliseconds(&text)?,
            SetValue::Default => None,
        };
        return Ok(Assignment {
            kept: Some((
                STATEMENT_TIMEOUT_METADATA.to_owned(),
                milliseconds.map(|milliseconds| milliseconds.to_string()),
            )),
            reported: None,
        });
    }
    if name == TIME_ZONE_SETTING {
        return Ok(match value {
            SetValue::Default => zone_reset(),
            SetValue::Text(zone) => zone_assignment(zone),
        });
    }
    let Some(reported) = reported_name(name) else {
        return Ok(Assignment::default());
    };
    Ok(match value {
        SetValue::Default => reset(name.to_owned(), reported),
        SetValue::Text(value) => {
            let value: String = match name == DATESTYLE_SETTING {
                true => {
                    let current: String = kept_value(metadata, DATESTYLE_SETTING)
                        .map_or_else(|| DEFAULT_DATE_STYLE.to_owned(), shown_date_style);
                    let default: String = metadata
                        .get(&format!("{STARTUP_SETTING_PREFIX}{DATESTYLE_SETTING}"))
                        .map_or_else(
                            || DEFAULT_DATE_STYLE.to_owned(),
                            |startup| shown_date_style(startup.clone()),
                        );
                    date_style(&value, (&current, &default))?
                }
                false => value,
            };
            Assignment {
                kept: Some((name.to_owned(), Some(value.clone()))),
                reported: Some((reported.to_owned(), value)),
            }
        }
    })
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
    let zone: String = shown_zone(&zone);
    Assignment {
        kept: Some((TIME_ZONE_METADATA.to_owned(), Some(zone.clone()))),
        reported: Some((TIME_ZONE_COLUMN.to_owned(), zone)),
    }
}

/// `zone`, an accepted `TimeZone` value, as PostgreSQL 17 shows it: an IANA zone by its own name, `America/New_York` for `america/new_york`, and any other value as written.
pub(crate) fn shown_zone(zone: &str) -> String {
    match time_zone_setting(zone) {
        Some(Zone::Named(named)) => named.name().to_owned(),
        _ => zone.to_owned(),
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
    let reported: String = match key == DATESTYLE_SETTING {
        true => shown_date_style(startup.clone()),
        false => startup.clone(),
    };
    Assignment {
        kept: Some((key.clone(), Some(startup.clone()))),
        reported: assignment.reported.map(|(name, _)| (name, reported)),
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

/// The answer to a `SET` or `RESET`, tagged `tag`, that does `assignment` to `client`'s connection: the setting kept or cleared, restored to its value on connecting where cleared (`restored`), noted for the transaction block, if one is open, as a `SET LOCAL` when `local` (`setting_frames::noted`), and reported back to the client when PostgreSQL reports it.
async fn applied(
    assignment: Assignment,
    (tag, local): (&str, bool),
    client: &mut dyn HookClient,
) -> PgWireResult<Response> {
    let Assignment { kept, reported } = restored(assignment, client.metadata());
    if let Some((key, value)) = kept {
        let mut metadata: HashMap<String, String> = std::mem::take(client.metadata_mut());
        let before: Option<String> = match value {
            Some(value) => metadata.insert(key.clone(), value),
            None => metadata.remove(&key),
        };
        *client.metadata_mut() = setting_frames::noted(metadata, &key, before, local);
    }
    if let Some((name, value)) = reported {
        client
            .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                name, value,
            )))
            .await?;
    }
    Ok(Response::Execution(Tag::new(tag)))
}

/// The answer to a `SET LOCAL` outside a transaction block, which changes nothing: PostgreSQL's warning, then the `SET` tag.
async fn warned_set_local(client: &mut dyn HookClient) -> PgWireResult<Response> {
    let warning: ErrorInfo = ErrorInfo::new(
        "WARNING".to_owned(),
        NO_ACTIVE_TRANSACTION.to_owned(),
        SET_LOCAL_OUTSIDE_BLOCK.to_owned(),
    );
    client
        .send_message(PgWireBackendMessage::NoticeResponse(warning.into()))
        .await?;
    Ok(Response::Execution(Tag::new("SET")))
}

/// The value a connection with `metadata` keeps for `setting`: the one it set, else the one it gave on connecting under any case.
fn kept_value(metadata: &HashMap<String, String>, setting: &str) -> Option<String> {
    metadata
        .get(setting)
        .or_else(|| {
            metadata
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(setting))
                .map(|(_, value)| value)
        })
        .cloned()
}

/// The value each setting PostgreSQL reports back has on a connection with `metadata`, under the name it is reported by: each of `PARAMETER_SETTINGS`, the one set, else the one given on connecting, else the default, and the time zone.
pub(crate) fn reported_settings(metadata: &HashMap<String, String>) -> Vec<(String, String)> {
    let mut reported: Vec<(String, String)> = PARAMETER_SETTINGS
        .iter()
        .map(|(setting, name)| {
            (
                (*name).to_owned(),
                match kept_value(metadata, setting) {
                    Some(value) if *setting == DATESTYLE_SETTING => shown_date_style(value),
                    Some(value) => value,
                    None => default_setting(setting).unwrap_or_default(),
                },
            )
        })
        .collect();
    reported.push((TIME_ZONE_COLUMN.to_owned(), session_zone(metadata)));
    reported
}

/// `metadata`, a connection's, with every setting it keeps reset, as `DISCARD ALL` resets them: each one `RESET` clears (`reset_assignment`), restored to the value given on connecting (`restored`).
pub(crate) fn reset_all(mut metadata: HashMap<String, String>) -> HashMap<String, String> {
    let names = PARAMETER_SETTINGS
        .iter()
        .map(|(setting, _)| *setting)
        .chain([TIME_ZONE_SETTING, STATEMENT_TIMEOUT_SETTING]);
    for name in names {
        if let Assignment {
            kept: Some((key, value)),
            ..
        } = restored(reset_assignment(name), &metadata)
        {
            match value {
                Some(value) => metadata.insert(key, value),
                None => metadata.remove(&key),
            };
        }
    }
    metadata
}

/// Reports to `client` each setting whose reported value (`reported_settings`) differs from `before`, as PostgreSQL reports a setting a statement changed.
pub(crate) async fn report_changes(
    before: &[(String, String)],
    client: &mut dyn HookClient,
) -> PgWireResult<()> {
    let changed: Vec<(String, String)> = reported_settings(client.metadata())
        .into_iter()
        .filter(|setting: &(String, String)| !before.contains(setting))
        .collect();
    for (name, value) in changed {
        client
            .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                name, value,
            )))
            .await?;
    }
    Ok(())
}

/// What the startup parameter `options`, as a client sends it, sets: each `-c name=value`, `-cname=value` or `--name=value` it holds, split as PostgreSQL splits it, on spaces a backslash does not escape, with each name in lower case and its dashes read as underscores; other switches set nothing.
fn option_settings(options: &str) -> Result<Vec<(String, String)>, SettingRefusal> {
    let mut words: Vec<String> = vec![String::new()];
    let mut escaped: bool = false;
    for character in options.chars() {
        match (escaped, character) {
            (false, '\\') => escaped = true,
            (false, space) if space.is_whitespace() => words.push(String::new()),
            (_, character) => {
                escaped = false;
                if let Some(word) = words.last_mut() {
                    word.push(character);
                }
            }
        }
    }
    let words: Vec<String> = words.into_iter().filter(|word| !word.is_empty()).collect();
    let mut settings: Vec<(String, String)> = Vec::new();
    let mut after_switch: bool = false;
    for word in &words {
        let assignment: Option<(&str, &str)> = match (after_switch, word.as_str()) {
            (true, assignment) => Some((SHORT_SWITCH_NAMED, assignment)),
            (false, SETTING_SWITCH) => None,
            (false, word) => word
                .strip_prefix(LONG_SETTING_PREFIX)
                .map(|assignment| (LONG_SETTING_PREFIX, assignment))
                .or_else(|| {
                    word.strip_prefix(SETTING_SWITCH)
                        .map(|assignment| (SHORT_SWITCH_NAMED, assignment))
                }),
        };
        after_switch = word == SETTING_SWITCH && !after_switch;
        let Some((switch, assignment)) = assignment else {
            continue;
        };
        let Some((name, value)) = assignment.split_once('=') else {
            return Err(SettingRefusal {
                message: format!("{switch}{assignment} requires a value"),
                detail: None,
                hint: None,
            });
        };
        settings.push((
            name.to_ascii_lowercase().replace('-', "_"),
            value.to_owned(),
        ));
    }
    Ok(settings)
}

/// `metadata`, a connection's, with what its startup `options` (`option_settings`) do, as PostgreSQL applies them before the other startup parameters: each setting it keeps (`set_assignment`) kept, and kept apart as its value on connecting, for `RESET` to restore, unless the client gave that setting as a startup parameter of its own, which wins; a setting given twice keeps its last value.
pub(crate) fn apply_startup_options(
    mut metadata: HashMap<String, String>,
) -> PgWireResult<HashMap<String, String>> {
    let Some(options) = metadata.get(OPTIONS_PARAMETER).cloned() else {
        return Ok(metadata);
    };
    let given: Vec<String> = metadata
        .keys()
        .map(|key: &String| key.to_ascii_lowercase())
        .collect();
    let settings: Vec<(String, String)> =
        option_settings(&options).map_err(|refusal| refusal_error(refusal, FATAL, SYNTAX_ERROR))?;
    for (name, value) in settings {
        let given: bool = given.contains(&name);
        let Assignment { kept, .. } = set_assignment(&name, SetValue::Text(value), &metadata)
            .map_err(|refusal| refusal_error(refusal, FATAL, INVALID_PARAMETER_VALUE))?;
        if let (false, Some((key, Some(value)))) = (given, kept) {
            metadata.insert(format!("{STARTUP_SETTING_PREFIX}{key}"), value.clone());
            metadata.insert(key, value);
        }
    }
    Ok(metadata)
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
            SessionStatement::Set { local: true, .. }
                if !setting_frames::in_block(client.metadata()) =>
            {
                warned_set_local(client).await
            }
            SessionStatement::Set { name, value, local } => {
                let value: SetValue = word_value(name, value.as_deref());
                match set_assignment(name, value, client.metadata()) {
                    Ok(assignment) => applied(assignment, ("SET", *local), client).await,
                    Err(refusal) => Err(refusal_error(refusal, "ERROR", INVALID_PARAMETER_VALUE)),
                }
            }
            SessionStatement::Reset { name } => {
                applied(reset_assignment(name), ("RESET", false), client).await
            }
            _ => return None,
        })
    }
}
