//! `model_joins`: the many-to-one joins out of one model.

use crate::graph::_helpers::edges::outgoing_joins;
use crate::graph::models::JoinStep;
use crate::ir::models::SemanticProject;

/// The joins rows of `model` take to one row of another model, `first` when `model` starts the path.
pub fn model_joins(project: &SemanticProject, model: &str, first: bool) -> Vec<JoinStep> {
    outgoing_joins(project, model, first)
}
