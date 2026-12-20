//! `render_diagnostics`: diagnostics as `sqlmetric` writes them to stderr.

use crate::diagnostics::main::render_diagnostic::render_diagnostic;
use crate::diagnostics::models::Diagnostic;

/// Each diagnostic rendered on its own lines.
pub fn render_diagnostics(diagnostics: &[Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| format!("{}\n", render_diagnostic(diagnostic)))
        .collect()
}
