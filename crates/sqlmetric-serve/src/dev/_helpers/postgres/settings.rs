//! `ServerSettings`: answers `SET` for the settings a connection keeps and `SHOW` for the settings drivers read, as PostgreSQL 17.12 would. Its handling of `SET`, and of `SHOW` beyond `SHOW_SETTINGS` and the time zone, is adapted from datafusion-postgres 0.19's settings hook.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{DataType, Field, Schema};
use datafusion::common::{DFSchema, ParamValues, ToDFSchema};
use datafusion::logical_expr::{EmptyRelation, LogicalPlan, LogicalPlanBuilder, lit};
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::{Expr, Set, Statement};
use pgwire::api::auth::DefaultServerParameterProvider;
use pgwire::api::results::{DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response, Tag};
use pgwire::api::{ClientInfo, Type};
use pgwire::error::{PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use pgwire::messages::startup::ParameterStatus;
use pgwire::types::format::FormatOptions;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::constants::{
    CATALOGS_COLUMN, CATALOGS_SETTING, PARAMETER_SETTINGS, SHOW_SETTINGS,
    STATEMENT_TIMEOUT_METADATA, STATEMENT_TIMEOUT_SETTING, STATEMENT_TIMEOUT_UNITS, TIME_ZONE,
    TIME_ZONE_COLUMN, TIME_ZONE_METADATA, TIME_ZONE_NAMES, UNSUPPORTED_SHOW_COLUMN,
};
use crate::dev::models::Assignment;

/// Answers `SET` and `SHOW`.
#[derive(Debug)]
pub(crate) struct ServerSettings;

/// The column and value `statement` shows, when it shows a setting: each in `SHOW_SETTINGS`; the time zone, `zone`, the one the client set, else Etc/UTC, as the startup parameter says, where `SET TIME ZONE DEFAULT` and `LOCAL` mean Etc/UTC too; and the catalogs and the `statement_timeout`. Any other setting is the one the client set or pgwire's default, else an empty `unsupported_show_statement`.
fn shown(
    statement: &Statement,
    client: &(dyn ClientInfo + Send + Sync),
    session_context: &SessionContext,
) -> Option<(String, String)> {
    let catalogs = || {
        (
            CATALOGS_COLUMN.to_owned(),
            session_context.catalog_names().join(", "),
        )
    };
    let variable = match statement {
        Statement::ShowCatalogs { .. } => return Some(catalogs()),
        Statement::ShowVariable { variable } => variable,
        _ => return None,
    };
    let names: Vec<String> = variable
        .iter()
        .map(|part| part.value.to_lowercase())
        .collect();
    let asked: String = names.join(" ");
    if TIME_ZONE_NAMES.contains(&asked.as_str()) {
        let zone: String = client
            .metadata()
            .get(TIME_ZONE_METADATA)
            .filter(|zone| {
                !zone.eq_ignore_ascii_case("default") && !zone.eq_ignore_ascii_case("local")
            })
            .map_or_else(|| TIME_ZONE.to_owned(), String::clone);
        return Some((TIME_ZONE_COLUMN.to_owned(), zone));
    }
    if let Some((_, column, value)) = SHOW_SETTINGS.iter().find(|(name, _, _)| *name == asked) {
        return Some(((*column).to_owned(), (*value).to_owned()));
    }
    if asked == CATALOGS_SETTING {
        return Some(catalogs());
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
        return Some((asked, timeout));
    }
    let first: String = names.into_iter().next().unwrap_or_default();
    match client
        .metadata()
        .get(&first)
        .cloned()
        .or_else(|| default_setting(&first))
    {
        Some(value) => Some((first, value)),
        None => Some((UNSUPPORTED_SHOW_COLUMN.to_owned(), String::new())),
    }
}

/// pgwire's default for the setting `name`, of those a connection may set.
pub(crate) fn default_setting(name: &str) -> Option<String> {
    let format: FormatOptions = FormatOptions::default();
    let server: DefaultServerParameterProvider = DefaultServerParameterProvider::default();
    match name {
        "bytea_output" => Some(format.bytea_output),
        "datestyle" => Some(format.date_style),
        "intervalstyle" => Some(format.interval_style),
        "extra_float_digits" => Some(format.extra_float_digits.to_string()),
        "application_name" => Some(server.application_name.unwrap_or_default()),
        "search_path" => Some(server.search_path),
        _ => None,
    }
}

/// One text row holding `value` under `column`.
fn answer((column, value): (String, String)) -> PgWireResult<Response> {
    let fields: Arc<Vec<FieldInfo>> = Arc::new(vec![FieldInfo::new(
        column,
        None,
        None,
        Type::VARCHAR,
        FieldFormat::Text,
    )]);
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

/// What `statement`, a `SET`, does to the connection: a `statement_timeout`, a setting of `PARAMETER_SETTINGS` or the time zone is kept for it, and the last two reported back to the client as PostgreSQL reports them; any other `SET` is answered without effect, as DataFusion takes none of them.
fn assignment(statement: &Statement) -> Option<Assignment> {
    let Statement::Set(assignment) = statement else {
        return None;
    };
    Some(match assignment {
        Set::SingleAssignment {
            scope: None,
            hivevar: false,
            variable,
            values,
        } => {
            let name: String = variable.to_string().to_lowercase();
            let reported: Option<&&str> = PARAMETER_SETTINGS
                .iter()
                .find(|(setting, _)| *setting == name)
                .map(|(_, reported)| reported);
            match (values.first(), reported) {
                (value, _) if name == STATEMENT_TIMEOUT_SETTING => {
                    let value: String = value.map(ToString::to_string).unwrap_or_default();
                    Assignment {
                        kept: Some((
                            STATEMENT_TIMEOUT_METADATA.to_owned(),
                            timeout_milliseconds(value.trim_matches('"').trim_matches('\''))
                                .map(|milliseconds| milliseconds.to_string()),
                        )),
                        reported: None,
                    }
                }
                (Some(Expr::Value(value)), Some(reported)) => {
                    let value: String = value.clone().into_string().unwrap_or_default();
                    Assignment {
                        kept: Some((name, Some(value.clone()))),
                        reported: Some(((*reported).to_owned(), value)),
                    }
                }
                _ => Assignment::default(),
            }
        }
        Set::SetTimeZone {
            local: false,
            value,
        } => {
            let zone: String = value
                .to_string()
                .trim_matches('"')
                .trim_matches('\'')
                .to_owned();
            Assignment {
                kept: Some((TIME_ZONE_METADATA.to_owned(), Some(zone.clone()))),
                reported: Some((TIME_ZONE_COLUMN.to_owned(), zone)),
            }
        }
        _ => Assignment::default(),
    })
}

/// A plan of one row of `schema`'s columns, which a prepared `SET` or `SHOW` is described by.
fn one_row(schema: Schema) -> PgWireResult<LogicalPlan> {
    let schema: DFSchema = Arc::new(schema)
        .to_dfschema()
        .map_err(|error| PgWireError::ApiError(Box::new(error)))?;
    Ok(LogicalPlan::EmptyRelation(EmptyRelation {
        produce_one_row: true,
        schema: Arc::new(schema),
    }))
}

#[async_trait]
impl QueryHook for ServerSettings {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        if let Some(shown) = shown(statement, &*client, session_context) {
            return Some(answer(shown));
        }
        let Assignment { kept, reported } = assignment(statement)?;
        match kept {
            Some((key, Some(value))) => client.metadata_mut().insert(key, value),
            Some((key, None)) => client.metadata_mut().remove(&key),
            None => None,
        };
        if let Some((name, value)) = reported
            && let Err(error) = client
                .send_message(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                    name, value,
                )))
                .await
        {
            return Some(Err(error));
        }
        Some(Ok(Response::Execution(Tag::new("SET"))))
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        if let Some((column, value)) = shown(statement, client, session_context) {
            return Some(
                LogicalPlanBuilder::empty(true)
                    .project(vec![lit(value).alias(column)])
                    .and_then(LogicalPlanBuilder::build)
                    .map_err(|error| PgWireError::ApiError(Box::new(error))),
            );
        }
        match statement {
            Statement::Set(_) => Some(one_row(Schema::empty())),
            Statement::ShowStatus { .. } => Some(one_row(Schema::new(vec![Field::new(
                "show",
                DataType::Utf8,
                false,
            )]))),
            _ => None,
        }
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        _params: &ParamValues,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        self.handle_simple_query(statement, session_context, client)
            .await
    }
}
