//! `plan_query`: the DuckDB SQL answering a metric query.

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::planner::models::{MetricQuery, PlannedQuery};
use crate::planner::types::Planning;

/// The SQL computing `query`'s metrics over `project`, one row per group, or why it cannot be planned.
pub fn plan_query(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    Planning::Duckdb.plan_query(project, query)
}
