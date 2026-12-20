//! `dev_session`: the catalog `sqlmetric dev` serves.

use std::sync::{Arc, Mutex};

use datafusion::common::TableReference;
use datafusion::execution::session_state::SessionStateBuilder;
use datafusion::prelude::{SessionConfig, SessionContext};
use datafusion_postgres::datafusion_pg_catalog::pg_catalog::context::EmptyContextProvider;
use datafusion_postgres::datafusion_pg_catalog::setup_pg_catalog;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;

use crate::dev::_helpers::metric_scan_exec::{MetricQueryPlanner, SharedConnection};
use crate::dev::_helpers::pushdown_rule::MetricPushdown;
use crate::dev::_helpers::view_columns::view_columns;
use crate::dev::_helpers::view_table::ViewTable;
use crate::dev::constants::{DATABASE, SCHEMA};
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// A session listing each semantic view of `project` as a table in `pg_catalog` and `information_schema`, its columns typed by planning through the DuckDB database behind `connection` with `context`; views and columns that cannot be planned are left out and named. Only views are listed, so no client reaches a model or warehouse table. Each aggregate of a view's metrics is answered by one metric query the core plans with `context`, run on that database.
pub fn dev_session(
    project: &SemanticProject,
    connection: &duckdb::Connection,
    context: &QueryContext,
) -> Result<DevSession, ServeError> {
    let session: SessionContext = answering_session(project, connection, context)?;
    setup_pg_catalog(&session, DATABASE, EmptyContextProvider)
        .map_err(|error| ServeError::Catalog(error.to_string()))?;
    let mut views: Vec<String> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    for view in &project.views {
        match view_columns(project, view, (connection, context)) {
            Ok((fields, left_out)) => {
                omitted.extend(left_out);
                session
                    .register_table(
                        TableReference::bare(view.name.as_str()),
                        Arc::new(ViewTable::new(&view.name, fields, &view.metrics)),
                    )
                    .map_err(|error| ServeError::Catalog(error.to_string()))?;
                views.push(view.name.clone());
            }
            Err(reason) => omitted.push(format!("view {}: {reason}", view.name)),
        }
    }
    if views.is_empty() {
        return Err(ServeError::NoViews { omitted });
    }
    Ok(DevSession {
        context: Arc::new(session),
        views,
        omitted,
    })
}

/// A DataFusion session that answers each aggregate over a view with one metric query of `project`, planned with `context` and run on the database behind `connection`.
fn answering_session(
    project: &SemanticProject,
    connection: &duckdb::Connection,
    context: &QueryContext,
) -> Result<SessionContext, ServeError> {
    let config: SessionConfig = SessionConfig::new()
        .with_information_schema(true)
        .with_default_catalog_and_schema(DATABASE, SCHEMA);
    let shared: SharedConnection = Arc::new(Mutex::new(
        connection
            .try_clone()
            .map_err(|error| ServeError::Catalog(error.to_string()))?,
    ));
    let state = SessionStateBuilder::new()
        .with_config(config)
        .with_default_features()
        .with_optimizer_rule(Arc::new(MetricPushdown {
            project: Arc::new(project.clone()),
            context: context.clone(),
        }))
        .with_query_planner(Arc::new(MetricQueryPlanner { connection: shared }))
        .build();
    Ok(SessionContext::new_with_state(state))
}
