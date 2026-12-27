//! `generation`: what callers sign in to for one reading of the project.

use std::path::Path;
use std::sync::Arc;

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;

use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::caller_catalog::caller_catalog;
use crate::dev::errors::ServeError;
use crate::dev::models::{Caller, ContextCatalogs, Generation, SignedInCaller};
use crate::dev::types::CallerViews;

/// A generation, each caller's name with the views it reads, and each view or column left out.
pub(crate) type BuiltGeneration = (Generation, Vec<(String, Vec<String>)>, Vec<String>);

/// Each of `callers` signed in to the views of `project` its context reads, typed by planning through `connection`, a connection to the DuckDB database at `target`, and answered from `warehouse`; callers sharing a context share one catalog, which is kept for callers signed in by access token with that context. A view or column left out for a caller is named with the caller; fails when `callers` is not empty and none reads any view.
pub(crate) fn generation(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    callers: &[Caller],
    warehouse: Arc<Warehouse>,
) -> Result<BuiltGeneration, ServeError> {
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
    let catalogs: Arc<ContextCatalogs> = Arc::new(ContextCatalogs {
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
    });
    Ok((
        Generation {
            callers: signed_in,
            catalogs,
        },
        views,
        omitted,
    ))
}
