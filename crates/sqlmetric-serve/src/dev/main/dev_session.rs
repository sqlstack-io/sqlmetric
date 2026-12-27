//! `dev_session`: the catalog `sqlmetric dev` serves.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::SemanticView;

use crate::cache::models::ResultCache;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_columns::view_columns;
use crate::dev::_helpers::views::view_source::engine_view;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::errors::ServeError;
use crate::dev::models::{DevSession, ViewSource};

/// A session listing each semantic view of `project` as a table in `pg_catalog` and `information_schema`, its columns typed by planning through `connection`, a connection to the DuckDB database at `target`, with `context`; views and columns that cannot be planned, and views with a column of a type the engine does not answer, are left out and named. Only views are listed, so no client reaches a model or warehouse table. Each aggregate of a view's metrics is answered by one metric query the core plans with `context`, read from `target` through `cache` when one is given.
pub fn dev_session(
    project: &SemanticProject,
    (target, connection): (&Path, &duckdb::Connection),
    context: &QueryContext,
    cache: Option<Arc<ResultCache>>,
) -> Result<DevSession, ServeError> {
    let (sender, problems) = tokio::sync::mpsc::unbounded_channel();
    let warehouse: Arc<Warehouse> = Arc::new(Warehouse {
        path: std::path::absolute(target)?,
        cache,
        live: std::sync::Mutex::new(std::sync::Weak::new()),
        problems: sender,
    });
    let shared: Arc<SemanticProject> = Arc::new(project.clone());
    let mut engine_views: HashMap<String, Arc<SemanticView>> = HashMap::new();
    let mut views: Vec<String> = Vec::new();
    let mut omitted: Vec<String> = Vec::new();
    for view in &project.views {
        let fields = match view_columns(project, view, (connection, context)) {
            Ok((fields, left_out)) => {
                omitted.extend(left_out);
                fields
            }
            Err(reason) => {
                omitted.push(format!("view {}: {reason}", view.name));
                continue;
            }
        };
        let source: ViewSource = ViewSource {
            project: Arc::clone(&shared),
            context: context.clone(),
            warehouse: Arc::clone(&warehouse),
            view: ViewTable::new(&view.name, fields, &view.metrics),
        };
        match engine_view(source) {
            Ok(engine) => {
                engine_views.insert(view.name.clone(), Arc::new(engine));
                views.push(view.name.clone());
            }
            Err(column) => omitted.push(format!(
                "view {}: column {column} has a type sqlmetric dev does not serve",
                view.name
            )),
        }
    }
    if views.is_empty() {
        return Err(ServeError::NoViews { omitted });
    }
    Ok(DevSession {
        views,
        omitted,
        problems,
        engine_views: Arc::new(engine_views),
    })
}
