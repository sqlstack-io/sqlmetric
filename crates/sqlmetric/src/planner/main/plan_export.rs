//! `plan_export`: the DuckDB statements that materialize a semantic view's export.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Export, SemanticProject};
use crate::ir::types::Materialization;
use crate::planner::_helpers::rows::quoted;
use crate::planner::_helpers::view::{exported, overwritten, refusal};
use crate::planner::main::plan_query::plan_query;
use crate::planner::models::{MetricQuery, PlannedExport, PlannedQuery};

/// The relation view `name` exports to and the statements that write it: every metric of the view by every dimension, after its default filters, or why it cannot be exported. Like `plan_query`, it expects a project `project_diagnostics` finds no errors in.
pub fn plan_export(
    project: &SemanticProject,
    name: &str,
) -> Result<PlannedExport, Vec<Diagnostic>> {
    let Some(view) = project.views.iter().find(|view| view.name == name) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("the export names view \"{name}\", which is not defined"),
            None,
        )]);
    };
    let export: &Export = exported(view)?;
    let table: &str = export.name.as_deref().unwrap_or(&view.name);
    if let Some(relation) = overwritten(project, export.schema.as_deref(), table) {
        return Err(vec![refusal(
            view,
            format!(
                "view \"{}\" exports to \"{table}\", which would replace relation {relation} the project reads; export it under another schema or name",
                view.name
            ),
        )]);
    }
    let query: PlannedQuery = plan_query(
        project,
        &MetricQuery {
            view: Some(view.name.clone()),
            ..MetricQuery::default()
        },
    )?;
    let kind: &str = match export.materialized {
        Materialization::Table => "TABLE",
        Materialization::View => "VIEW",
    };
    let (relation, mut statements) = match &export.schema {
        Some(schema) => (
            format!("{}.{}", quoted(schema), quoted(table)),
            vec![format!("CREATE SCHEMA IF NOT EXISTS {}", quoted(schema))],
        ),
        None => (quoted(table), Vec::new()),
    };
    statements.push(format!(
        "CREATE OR REPLACE {kind} {relation} AS\n{}",
        query.sql
    ));
    Ok(PlannedExport {
        view: view.name.clone(),
        statements,
        relation,
        materialized: export.materialized,
        query,
    })
}
