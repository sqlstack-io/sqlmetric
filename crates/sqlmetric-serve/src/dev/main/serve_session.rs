//! `serve_session`: the catalogs `sqlmetric serve` signs callers in to.

use std::path::Path;
use std::sync::Arc;

use sqlmetric::ir::models::SemanticProject;

use crate::cache::models::ResultCache;
use crate::dev::_helpers::views::caller_catalog::shared_warehouse;
use crate::dev::_helpers::views::generation::generation;
use crate::dev::errors::ServeError;
use crate::dev::models::{Caller, ServeSession};

/// A session signing in each of `callers` to the semantic views of `project` its context reads, typed by planning through `connection`, a connection to the DuckDB database at `target`, and read from `target` through `cache` when one is given, so the cache keeps each context's answers apart. Callers sharing a context share one catalog. A view or column left out for a caller is named with the caller; fails when the tokens file names callers and none reads any view. A caller signed in by access token later has its catalog built for its context then, and the catalogs built here are kept for contexts they share.
pub fn serve_session(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    callers: &[Caller],
    cache: Option<Arc<ResultCache>>,
) -> Result<ServeSession, ServeError> {
    let (warehouse, problems) = shared_warehouse(target, cache)?;
    let (generation, views, omitted) =
        generation(project, (target, connection), callers, warehouse)?;
    Ok(ServeSession {
        views,
        omitted,
        problems,
        generation,
    })
}
