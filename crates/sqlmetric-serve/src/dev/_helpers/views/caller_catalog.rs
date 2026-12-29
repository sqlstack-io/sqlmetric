//! The warehouse every caller's views read, and the views one caller's context lists.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use duckdb::arrow::datatypes::Field;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::SemanticView;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::postgres::engine::engine_listings;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::row_counts::{counting_project, row_source};
use crate::dev::_helpers::views::row_ranges::{OfferedRange, ranged_project, row_filters};
use crate::dev::_helpers::views::view_columns::{metric_type, view_columns};
use crate::dev::_helpers::views::view_source::engine_view;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::errors::ServeError;
use crate::dev::models::{ViewCatalog, ViewSource};
use crate::dev::types::CallerViews;

/// The warehouse at `target` that every view reads, through `cache` when one is given, and where the result cache problems its scans meet arrive. One warehouse serves every caller, since its scans share one read-only handle on the file.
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

/// The views of `project` a caller with `context` reads, their columns typed by planning through `connection`, each answered from `warehouse`; with the names of those listed, and each view or column left out and why, such as a view whose rls reads a context key `context` does not hold, or a column of a type the engine does not answer.
pub(crate) fn caller_catalog(
    project: &Arc<SemanticProject>,
    connection: &duckdb::Connection,
    context: &QueryContext,
    warehouse: &Arc<Warehouse>,
) -> CallerViews {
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
        let (planning, ranges) = ranged_project(project, view);
        let range_fields: Vec<(String, bool, Field)> = ranges
            .into_iter()
            .filter_map(|range| range_field(&fields, range))
            .collect();
        let (counting, row_count): (Arc<SemanticProject>, Result<Field, String>) =
            match counting_project(&planning, view) {
                Ok((counting, reference)) => {
                    let typed = metric_type(&counting, view, &reference, (connection, context))
                        .map(|data_type| Field::new(reference, data_type, true))
                        .map_err(|reason| {
                            format!(
                                "semantic view \"{}\" cannot count its rows: {reason}",
                                view.name
                            )
                        });
                    (counting, typed)
                }
                Err(reason) => (Arc::clone(&planning), Err(reason)),
            };
        let rows = row_source(project, view);
        let source: ViewSource = ViewSource {
            project: planning,
            ranges: range_fields,
            row_filters: row_filters(project, view),
            counting,
            context: context.clone(),
            warehouse: Arc::clone(warehouse),
            view: ViewTable::new(&view.name, fields, &view.metrics),
            row_count: None,
            rows,
        };
        match engine_view(source, row_count) {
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
    let mut readable: SemanticProject = project.as_ref().clone();
    readable
        .views
        .retain(|view| engine_views.contains_key(&view.name));
    let catalog: ViewCatalog = ViewCatalog {
        readable: Arc::new(readable),
        listings: Arc::new(engine_listings(&engine_views)),
        views: Arc::new(engine_views),
        context: context.clone(),
        warehouse: Arc::clone(warehouse),
    };
    (catalog, views, omitted)
}

/// `range` with the column its hidden metric is read as: named as that metric, typed as the view's column of the metric it ranges over, since a minimum or maximum keeps its values' type; none when the view lists no such column.
fn range_field(
    fields: &[Field],
    (metric, largest, reads): OfferedRange,
) -> Option<(String, bool, Field)> {
    let field: &Field = fields.iter().find(|field| *field.name() == metric)?;
    let typed: Field = Field::new(reads, field.data_type().clone(), true);
    Some((metric, largest, typed))
}
