//! `dev_session`: the catalog `sqlmetric dev` serves.

use std::sync::Arc;

use datafusion::common::TableReference;
use datafusion::prelude::{SessionConfig, SessionContext};
use datafusion_postgres::datafusion_pg_catalog::pg_catalog::context::EmptyContextProvider;
use datafusion_postgres::datafusion_pg_catalog::setup_pg_catalog;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;

use crate::dev::_helpers::view_columns::view_columns;
use crate::dev::_helpers::view_table::ViewTable;
use crate::dev::constants::{DATABASE, SCHEMA};
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// A session listing each semantic view of `project` as a table in `pg_catalog` and `information_schema`, its columns typed by planning through the DuckDB database behind `connection` with `context`; views and columns that cannot be planned are left out and named. Only views are listed, so no client reaches a model or warehouse table.
pub fn dev_session(
    project: &SemanticProject,
    connection: &duckdb::Connection,
    context: &QueryContext,
) -> Result<DevSession, ServeError> {
    let config: SessionConfig = SessionConfig::new()
        .with_information_schema(true)
        .with_default_catalog_and_schema(DATABASE, SCHEMA);
    let session: SessionContext = SessionContext::new_with_config(config);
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
                        Arc::new(ViewTable::new(&view.name, fields)),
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
