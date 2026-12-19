//! `project_diagnostics`: everything wrong with a read project.

use crate::diagnostics::models::Diagnostic;
use crate::project::models::LoadedProject;
use crate::validation::main::validation_diagnostics::validation_diagnostics;

/// The problems reading `loaded` found, then the problems validating it finds.
pub fn project_diagnostics(loaded: &LoadedProject) -> Vec<Diagnostic> {
    [
        loaded.diagnostics.clone(),
        validation_diagnostics(&loaded.project),
    ]
    .concat()
}
