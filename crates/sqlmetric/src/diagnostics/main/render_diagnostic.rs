//! `render_diagnostic`: a diagnostic as people read it.

use crate::diagnostics::_helpers::codes::code_text;
use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::Severity;

/// `error[SM007]: <message>`, then `  --> <file> (<item>)` on its own line when the origin is known.
pub fn render_diagnostic(diagnostic: &Diagnostic) -> String {
    let severity: &str = match diagnostic.severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
    };
    let headline: String = format!(
        "{severity}[{}]: {}",
        code_text(diagnostic.code),
        diagnostic.message
    );
    match &diagnostic.origin {
        Some(origin) => format!("{headline}\n  --> {} ({})", origin.file, origin.item),
        None => headline,
    }
}
