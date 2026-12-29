//! `plan_export`: the DuckDB statements that materialize a semantic view's export.

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::planner::models::PlannedExport;
use crate::planner::types::Planning;

/// The relation view `name` exports to and the statements that write it: every metric of the view by every dimension, after its default filters, or why it cannot be exported. Like `plan_query`, it expects a project `project_diagnostics` finds no errors in.
pub fn plan_export(
    project: &SemanticProject,
    name: &str,
) -> Result<PlannedExport, Vec<Diagnostic>> {
    Planning::Duckdb.plan_export(project, name)
}
