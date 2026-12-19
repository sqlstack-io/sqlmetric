//! What validation reports.

use serde::Serialize;

use crate::diagnostics::types::{DiagnosticCode, Severity};
use crate::ir::models::Origin;

/// One problem found in a project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    /// The stable code naming the kind of problem.
    pub code: DiagnosticCode,
    /// Whether the problem stops the project compiling.
    pub severity: Severity,
    /// What is wrong, naming the definitions involved.
    pub message: String,
    /// Where the definition with the problem was read.
    pub origin: Option<Origin>,
}

impl Diagnostic {
    /// An error at `origin`.
    pub fn error(code: DiagnosticCode, message: String, origin: Option<&Origin>) -> Self {
        Self {
            code,
            severity: Severity::Error,
            message,
            origin: origin.cloned(),
        }
    }

    /// A warning at `origin`.
    pub fn warning(code: DiagnosticCode, message: String, origin: Option<&Origin>) -> Self {
        Self {
            code,
            severity: Severity::Warning,
            message,
            origin: origin.cloned(),
        }
    }
}
