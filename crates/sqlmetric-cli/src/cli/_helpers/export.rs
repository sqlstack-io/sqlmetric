//! `sqlmetric compile --view <view> --export`: print the statements that materialize a view's export.

use std::io::Write;
use std::process::ExitCode;

use serde_json::json;
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::planner::models::PlannedExport;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::{emit, json_text};
use crate::cli::_helpers::query::rendered;
use crate::cli::constants::{PROJECT_INVALID, QUERY_INVALID};
use crate::cli::models::Format;

/// Prints the statements writing `view`'s export to stdout, or its problems to stderr.
pub(crate) fn compile_export(
    loaded: &LoadedProject,
    (view, format): (&str, Format),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let project_problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    emit(stderr, &rendered(&project_problems));
    if project_problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return ExitCode::from(PROJECT_INVALID);
    }
    let planned: PlannedExport = match sqlmetric::plan_export(&loaded.project, view) {
        Ok(planned) => planned,
        Err(diagnostics) => {
            emit(stderr, &rendered(&diagnostics));
            return ExitCode::from(QUERY_INVALID);
        }
    };
    match format {
        Format::Text => emit(stdout, &format!("{};\n", planned.statements.join(";\n"))),
        Format::Json => emit(
            stdout,
            &json_text(&json!({
                "view": planned.view,
                "relation": planned.relation,
                "materialized": planned.materialized,
                "statements": planned.statements,
                "sql": planned.query.sql,
                "columns": planned.query.columns,
                "reads": planned.query.reads,
            })),
        ),
    }
    ExitCode::SUCCESS
}
