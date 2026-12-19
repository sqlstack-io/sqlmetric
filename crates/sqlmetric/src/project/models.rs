//! A read project and what reading it found.

use serde::Serialize;

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;

/// A project read into the IR, with the problems reading it found.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LoadedProject {
    /// The project, as far as it could be read.
    pub project: SemanticProject,
    /// Problems in definitions that were read, such as an unknown `agg`.
    pub diagnostics: Vec<Diagnostic>,
}
