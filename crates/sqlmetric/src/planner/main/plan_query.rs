//! `plan_query`: the DuckDB SQL answering a metric query.

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::ir::types::Granularity;
use crate::planner::_helpers::inputs::base_input;
use crate::planner::_helpers::rows::{home_time, input_ctes};
use crate::planner::_helpers::shape::{combined, query_shape, shape_diagnostics};
use crate::planner::_helpers::time::time_window;
use crate::planner::models::{BaseInput, MetricQuery, PlannedQuery, QueryShape, TimeWindow};

/// The SQL computing `query`'s metrics over `project`, one row per group, or why it cannot be planned.
pub fn plan_query(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    let mut diagnostics: Vec<Diagnostic> = shape_diagnostics(query);
    let window: TimeWindow = time_window(query).unwrap_or_else(|diagnostic| {
        diagnostics.push(diagnostic);
        TimeWindow {
            start: None,
            end: None,
        }
    });
    let mut inputs: Vec<BaseInput<'_>> = Vec::new();
    let mut default_grain: Option<Granularity> = None;
    for reference in &query.metrics {
        let resolved =
            base_input(project, reference).and_then(|input| Ok((home_time(&input)?, input)));
        match resolved {
            Ok((time, input)) => {
                default_grain = default_grain.max(time.map(|(_, own)| own));
                inputs.push(input);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    let shape: QueryShape = query_shape(project, query, (window, default_grain));
    let mut ctes: Vec<String> = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        match input_ctes(project, input, &shape, &format!("m{index}")) {
            Ok(sql) => ctes.push(sql),
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    if !diagnostics.is_empty() {
        let mut unique: Vec<Diagnostic> = Vec::new();
        for diagnostic in diagnostics {
            if !unique.contains(&diagnostic) {
                unique.push(diagnostic);
            }
        }
        return Err(unique);
    }
    let mut columns: Vec<String> = query.group_by.clone();
    columns.extend(query.metrics.iter().cloned());
    Ok(PlannedQuery {
        sql: format!("WITH {}\n{}", ctes.join(",\n"), combined(query)),
        columns,
    })
}
