//! `ServerSettings`: answers `SHOW` for the settings drivers read, as PostgreSQL 17.12 would.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::common::ParamValues;
use datafusion::logical_expr::{LogicalPlan, LogicalPlanBuilder, lit};
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use datafusion_postgres::QueryHook;
use datafusion_postgres::hooks::HookClient;
use datafusion_postgres::pgwire::api::results::{
    DataRowEncoder, FieldFormat, FieldInfo, QueryResponse, Response,
};
use datafusion_postgres::pgwire::api::{ClientInfo, Type};
use datafusion_postgres::pgwire::error::{PgWireError, PgWireResult};

use crate::dev::constants::{
    SHOW_SETTINGS, TIME_ZONE, TIME_ZONE_COLUMN, TIME_ZONE_METADATA, TIME_ZONE_NAMES,
};

/// Answers `SHOW` for each setting in `SHOW_SETTINGS` and for the time zone, which datafusion-postgres leaves unanswered or answers with its own values.
#[derive(Debug)]
pub(crate) struct ServerSettings;

/// The column and value `statement` shows, when it shows a setting this hook answers. The time zone is `zone`, the one the client set, else Etc/UTC, as the startup parameter says; `SET TIME ZONE DEFAULT` and `LOCAL` mean Etc/UTC too.
fn shown(statement: &Statement, zone: Option<&String>) -> Option<(String, String)> {
    let Statement::ShowVariable { variable } = statement else {
        return None;
    };
    let asked: String = variable
        .iter()
        .map(|part| part.value.to_lowercase())
        .collect::<Vec<String>>()
        .join(" ");
    if TIME_ZONE_NAMES.contains(&asked.as_str()) {
        let zone: String = zone
            .filter(|zone| {
                !zone.eq_ignore_ascii_case("default") && !zone.eq_ignore_ascii_case("local")
            })
            .map_or_else(|| TIME_ZONE.to_owned(), String::clone);
        return Some((TIME_ZONE_COLUMN.to_owned(), zone));
    }
    SHOW_SETTINGS
        .iter()
        .find(|(name, _, _)| *name == asked)
        .map(|(_, column, value)| ((*column).to_owned(), (*value).to_owned()))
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

#[async_trait]
impl QueryHook for ServerSettings {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        shown(statement, client.metadata().get(TIME_ZONE_METADATA)).map(answer)
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        shown(statement, client.metadata().get(TIME_ZONE_METADATA)).map(|(column, value)| {
            LogicalPlanBuilder::empty(true)
                .project(vec![lit(value).alias(column)])
                .and_then(LogicalPlanBuilder::build)
                .map_err(|error| PgWireError::ApiError(Box::new(error)))
        })
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        _params: &ParamValues,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        shown(statement, client.metadata().get(TIME_ZONE_METADATA)).map(answer)
    }
}
