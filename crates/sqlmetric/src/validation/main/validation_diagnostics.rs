//! `validation_diagnostics`: every problem that stops a project compiling, and likely mistakes.

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::validation::_helpers::metric_checks::metric_diagnostics;
use crate::validation::_helpers::model_checks::model_diagnostics;
use crate::validation::_helpers::names::name_diagnostics;
use crate::validation::_helpers::policy_checks::row_policy_diagnostics;
use crate::validation::_helpers::view_checks::view_diagnostics;

/// Broken references, unknown columns, invalid SQL, cycles, bad join paths and a missing time spine.
pub fn validation_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    [
        name_diagnostics(project),
        model_diagnostics(project),
        metric_diagnostics(project),
        view_diagnostics(project),
        row_policy_diagnostics(project),
    ]
    .concat()
}
