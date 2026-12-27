//! `serve_session`: the catalogs `sqlmetric serve` signs callers in to.

use std::path::Path;
use std::sync::Arc;

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;

use crate::cache::models::ResultCache;
use crate::dev::_helpers::views::caller_catalog::{caller_catalog, shared_warehouse};
use crate::dev::errors::ServeError;
use crate::dev::models::ContextCatalogs;
use crate::dev::models::{Caller, ServeSession, SignedInCaller};
use crate::dev::types::CallerViews;

/// A session signing in each of `callers` to the semantic views of `project` its context reads, typed by planning through `connection`, a connection to the DuckDB database at `target`, and read from `target` through `cache` when one is given, so the cache keeps each context's answers apart. Callers sharing a context share one catalog. A view or column left out for a caller is named with the caller; fails when the tokens file names callers and none reads any view. A caller signed in by access token later has its catalog built for its context then, and the catalogs built here are kept for contexts they share.
pub fn serve_session(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    callers: &[Caller],
    cache: Option<Arc<ResultCache>>,
) -> Result<ServeSession, ServeError> {
    let (warehouse, problems) = shared_warehouse(target, cache)?;
    let shared: Arc<SemanticProject> = Arc::new(project.clone());
    let mut built: Vec<(QueryContext, CallerViews)> = Vec::new();
    let mut signed_in: Vec<SignedInCaller> = Vec::with_capacity(callers.len());
    let mut views: Vec<(String, Vec<String>)> = Vec::with_capacity(callers.len());
    let mut omitted: Vec<String> = Vec::new();
    for caller in callers {
        let position: usize = match built
            .iter()
            .position(|(context, _)| *context == caller.context)
        {
            Some(position) => position,
            None => {
                let catalog = caller_catalog(&shared, connection, &caller.context, &warehouse);
                built.push((caller.context.clone(), catalog));
                built.len() - 1
            }
        };
        let (_, (catalog, listed, left_out)) = &built[position];
        omitted.extend(
            left_out
                .iter()
                .map(|reason| format!("for caller {}: {reason}", caller.name)),
        );
        views.push((caller.name.clone(), listed.clone()));
        signed_in.push(SignedInCaller {
            token_sha256: caller.token_sha256,
            name: caller.name.clone(),
            catalog: catalog.clone(),
        });
    }
    if !views.is_empty() && views.iter().all(|(_, listed)| listed.is_empty()) {
        return Err(ServeError::NoCallerViews { omitted });
    }
    Ok(ServeSession {
        views,
        omitted,
        callers: signed_in,
        problems,
        context_catalogs: Arc::new(ContextCatalogs {
            project: shared,
            target: std::path::absolute(target)?,
            warehouse,
            building: std::sync::Mutex::new(()),
            built: std::sync::Mutex::new(
                built
                    .into_iter()
                    .map(|(context, (catalog, _, _))| (context, catalog))
                    .collect(),
            ),
        }),
    })
}
