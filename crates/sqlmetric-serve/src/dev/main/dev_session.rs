//! `dev_session`: the catalog `sqlmetric dev` serves.

use std::path::Path;
use std::sync::Arc;

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;

use crate::cache::models::ResultCache;
use crate::dev::_helpers::views::caller_catalog::{caller_catalog, shared_warehouse};
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// A session listing each semantic view of `project` as a table in `pg_catalog` and `information_schema`, its columns typed by planning through `connection`, a connection to the DuckDB database at `target`, with `context`; views and columns that cannot be planned, and views with a column of a type the engine does not answer, are left out and named. Only views are listed, so no client reaches a model or warehouse table. Each aggregate of a view's metrics is answered by one metric query the core plans with `context`, read from `target` through `cache` when one is given.
pub fn dev_session(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    context: &QueryContext,
    cache: Option<Arc<ResultCache>>,
) -> Result<DevSession, ServeError> {
    let (warehouse, problems) = shared_warehouse(target, cache)?;
    let project: Arc<SemanticProject> = Arc::new(project.clone());
    let (catalog, views, omitted) = caller_catalog(&project, connection, context, &warehouse);
    if views.is_empty() {
        return Err(ServeError::NoViews { omitted });
    }
    Ok(DevSession {
        views,
        omitted,
        problems,
        catalog,
        project,
    })
}
