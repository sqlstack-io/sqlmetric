//! `render_summary`: the result of checking a project, as bare `sqlmetric compile` prints it.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::Severity;
use crate::ir::models::SemanticProject;
use crate::render::_helpers::layout::{json_text, plural};
use crate::render::models::SummaryJson;
use crate::render::types::OutputFormat;

/// A one-line summary such as `Compiled 11 semantic models, 36 metrics and 4 views: 0 errors and 0 warnings.`, or as JSON with the diagnostics; text leaves the diagnostics to `render_diagnostics`.
pub fn render_summary(
    project: &SemanticProject,
    diagnostics: &[Diagnostic],
    format: OutputFormat,
) -> String {
    let errors: usize = count(diagnostics, Severity::Error);
    match format {
        OutputFormat::Json => json_text(&SummaryJson {
            diagnostics,
            metrics: project.metrics.len(),
            ok: errors == 0,
            semantic_models: project.semantic_models.len(),
            views: project.views.len(),
        }),
        OutputFormat::Text => {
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
    }
}

/// How many of `diagnostics` have `severity`.
fn count(diagnostics: &[Diagnostic], severity: Severity) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == severity)
        .count()
}
