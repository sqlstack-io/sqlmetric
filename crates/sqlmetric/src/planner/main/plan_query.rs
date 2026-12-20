//! `plan_query`: the DuckDB SQL answering a metric query.

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::planner::_helpers::rows::all_input_ctes;
use crate::planner::_helpers::shape::{
    combined, distinct, inputs_grouping, query_shape, shape_diagnostics,
};
use crate::planner::_helpers::time::time_window;
use crate::planner::_helpers::tree::{coarsest_grain, metric_columns, metric_trees, shared_inputs};
use crate::planner::_helpers::view::viewed_query;
use crate::planner::models::{BaseInput, MetricQuery, PlannedQuery, QueryShape, TimeWindow};

/// The SQL computing `query`'s metrics over `project`, one row per group, or why it cannot be planned.
pub fn plan_query(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    let viewed: MetricQuery = viewed_query(project, query)?;
    let view_filters: usize = viewed.filters.len() - query.filters.len();
    let query: &MetricQuery = &viewed;
    let mut diagnostics: Vec<Diagnostic> = shape_diagnostics(query);
    let window: TimeWindow = time_window(query).unwrap_or_else(|diagnostic| {
        diagnostics.push(diagnostic);
        TimeWindow {
            start: None,
            end: None,
        }
    });
    let (nodes, unresolved) = metric_trees(project, (&query.metrics, &query.filters), view_filters);
    diagnostics.extend(unresolved);
    let inputs: Vec<&BaseInput<'_>> = shared_inputs(&nodes);
    let (default_grain, untimed) = coarsest_grain(&inputs);
    diagnostics.extend(untimed);
    let shape: QueryShape = query_shape(project, query, (window, default_grain));
    let (ctes, reads, uncomputable) = all_input_ctes(project, &inputs, &shape);
    diagnostics.extend(uncomputable);
    let (metrics, invalid) = metric_columns(&query.metrics, &nodes, &inputs);
    diagnostics.extend(invalid);
    let (columns_read, ungrouped) = inputs_grouping(project, query, &inputs);
    diagnostics.extend(ungrouped);
    if !diagnostics.is_empty() {
        return Err(distinct(diagnostics));
    }
    let mut columns: Vec<String> = query.group_by.clone();
    columns.extend(query.metrics.iter().cloned());
    Ok(PlannedQuery {
        sql: format!(
            "WITH {}\n{}",
            ctes.join(",\n"),
            combined(query, &columns_read, &metrics)
        ),
        columns,
        metrics: query.metrics.clone(),
        reads,
    })
}
