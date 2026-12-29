//! `sqlmetric compile`: compile a query or validate the project.

use std::io::Write;
use std::process::ExitCode;

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::emit;
use crate::cli::_helpers::query::compile_query;
use crate::cli::constants::{PROJECT_INVALID, QUERY_INVALID};
use crate::cli::models::{CompileArgs, Format};

/// Check availability even when the dialect is the only query option.
pub(crate) fn compile_command(
    loaded: &LoadedProject,
    arguments: &CompileArgs,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    if let Err(diagnostic) = sqlmetric::check_dialect(arguments.query.dialect) {
        emit(stderr, &sqlmetric::render_diagnostics(&[diagnostic]));
        return ExitCode::from(QUERY_INVALID);
    }
    let format = arguments.output.chosen();
    if arguments.query.is_set() {
        return compile_query(loaded, (&arguments.query, format), (stdout, stderr));
    }
    let diagnostics: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    let failed: bool = diagnostics
        .iter()
        .any(|diagnostic| diagnostic.severity == Severity::Error);
    if format == Format::Text {
        emit(stderr, &sqlmetric::render_diagnostics(&diagnostics));
    }
    emit(
        stdout,
        &sqlmetric::render_summary(&loaded.project, &diagnostics, format.into()),
    );
    if !failed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(PROJECT_INVALID)
    }
}
