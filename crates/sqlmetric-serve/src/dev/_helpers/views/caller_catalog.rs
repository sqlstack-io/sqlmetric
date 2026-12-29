//! The warehouse every caller's views read, and the views one caller's context lists.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_columns::view_columns;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::errors::ServeError;
use crate::dev::models::ViewCatalog;
use crate::dev::types::CallerViews;

/// The warehouse at `target` that every view reads, through `cache` when one is given, and where the result cache problems its reads meet arrive. One warehouse serves every caller, since its reads share one read-only handle on the file.
pub(crate) fn shared_warehouse(
    target: &Path,
    cache: Option<Arc<ResultCache>>,
) -> Result<(Arc<Warehouse>, UnboundedReceiver<CacheError>), ServeError> {
    let (sender, problems) = tokio::sync::mpsc::unbounded_channel();
    let warehouse: Arc<Warehouse> = Arc::new(Warehouse {
        path: std::path::absolute(target)?,
        cache,
        live: std::sync::Mutex::new(std::sync::Weak::new()),
        problems: sender,
    });
    Ok((warehouse, problems))
}

/// The views of `project` a caller with `context` reads, their columns typed by planning through `connection`, each answered from `warehouse`; with the names of those listed, and each view or column left out and why, such as a view whose rls reads a context key `context` does not hold.
pub(crate) fn caller_catalog(
    project: &Arc<SemanticProject>,
    connection: &duckdb::Connection,
    context: &QueryContext,
    warehouse: &Arc<Warehouse>,
) -> CallerViews {
    let mut tables: HashMap<String, Arc<ViewTable>> = HashMap::new();
    let mut views: Vec<String> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    for view in &project.views {
        match view_columns(project, view, (connection, context)) {
            Ok((fields, left_out)) => {
                omitted.extend(left_out);
                let table: ViewTable = ViewTable::new(fields, &view.metrics);
                tables.insert(view.name.clone(), Arc::new(table));
                views.push(view.name.clone());
            }
            Err(reason) => omitted.push(format!("view {}: {reason}", view.name)),
        }
    }
    let mut readable: SemanticProject = project.as_ref().clone();
    readable
        .views
        .retain(|view| tables.contains_key(&view.name));
    let catalog: ViewCatalog = ViewCatalog {
        views: Arc::new(tables),
        project: Arc::new(readable),
        context: context.clone(),
        warehouse: Arc::clone(warehouse),
    };
    (catalog, views, omitted)
}
