//! `plan_sql`: the DuckDB SQL answering a Semantic SQL statement over a semantic view.

use crate::context::types::QueryContext;
use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::planner::models::PlannedQuery;
use crate::planner::types::Planning;

/// The plan answering `sql`, such as `SELECT order__channel, revenue FROM sales GROUP BY 1`, in its column order.
pub fn plan_sql(
    project: &SemanticProject,
    sql: &str,
    context: &QueryContext,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    Planning::Duckdb.plan_sql(project, sql, context)
}
