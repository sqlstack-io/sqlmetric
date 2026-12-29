//! `sqlmetric compile --view <view> --export`: print the statements that materialize a view's export.

use std::io::Write;
use std::process::ExitCode;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::planner::models::PlannedExport;
use sqlmetric::planner::types::Planning;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::emit;
use crate::cli::constants::{PROJECT_INVALID, QUERY_INVALID};
use crate::cli::models::Format;

/// Prints the statements writing `view`'s export to stdout, or its problems to stderr.
pub(crate) fn compile_export(
    loaded: &LoadedProject,
    (view, format, planning): (&str, Format, Planning),
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let project_problems: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    emit(stderr, &sqlmetric::render_diagnostics(&project_problems));
    if project_problems
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error)
    {
        return ExitCode::from(PROJECT_INVALID);
    }
    let planned: PlannedExport = match planning.plan_export(&loaded.project, view) {
        Ok(planned) => planned,
        Err(diagnostics) => {
            emit(stderr, &sqlmetric::render_diagnostics(&diagnostics));
            return ExitCode::from(QUERY_INVALID);
        }
    };
    emit(stdout, &sqlmetric::render_export(&planned, format.into()));
    ExitCode::SUCCESS
}
