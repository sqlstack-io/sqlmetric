//! `sqlmetric compile` without query flags: validates the project.

use std::io::Write;
use std::process::ExitCode;

use serde_json::json;
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric::project::models::LoadedProject;

use crate::cli::_helpers::output::{emit, json_text};
use crate::cli::constants::PROJECT_INVALID;
use crate::cli::models::Format;

/// Writes the diagnostics to stderr and a one-line summary to stdout; fails when any is an error.
pub(crate) fn compile_command(
    loaded: &LoadedProject,
    format: Format,
    (stdout, stderr): (&mut dyn Write, &mut dyn Write),
) -> ExitCode {
    let diagnostics: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    let errors: usize = count(&diagnostics, Severity::Error);
    let project: &SemanticProject = &loaded.project;
    match format {
        Format::Json => emit(
            stdout,
            &json_text(&json!({
                "ok": errors == 0,
                "semantic_models": project.semantic_models.len(),
                "metrics": project.metrics.len(),
                "views": project.views.len(),
                "diagnostics": diagnostics,
            })),
        ),
        Format::Text => {
            for diagnostic in &diagnostics {
                emit(
                    stderr,
                    &format!("{}\n", sqlmetric::render_diagnostic(diagnostic)),
                );
            }
            emit(stdout, &summary(project, &diagnostics));
        }
    }
    if errors == 0 {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(PROJECT_INVALID)
    }
}

/// `Compiled 11 semantic models, 36 metrics and 4 views: 0 errors and 0 warnings.`
fn summary(project: &SemanticProject, diagnostics: &[Diagnostic]) -> String {
    let errors: usize = count(diagnostics, Severity::Error);
    let verb: &str = if errors == 0 {
        "Compiled"
    } else {
        "Failed to compile"
    };
    format!(
        "{verb} {}, {} and {}: {} and {}.\n",
        plural(project.semantic_models.len(), "semantic model"),
        plural(project.metrics.len(), "metric"),
        plural(project.views.len(), "view"),
        plural(errors, "error"),
        plural(count(diagnostics, Severity::Warning), "warning"),
    )
}

fn count(diagnostics: &[Diagnostic], severity: Severity) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .count()
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}
