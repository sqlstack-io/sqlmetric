//! `join_paths`: every way rows of one model reach a row of another.

use crate::graph::_helpers::edges::outgoing_joins;
use crate::graph::constants::MAX_JOIN_STEPS;
use crate::graph::models::{JoinPath, JoinStep};
use crate::ir::models::SemanticProject;

/// Every chain of many-to-one joins from `from` to `to` that visits no model and joins on no entity twice; two make a diamond.
pub fn join_paths(project: &SemanticProject, from: &str, to: &str) -> Vec<JoinPath> {
    let mut found: Vec<JoinPath> = Vec::new();
    let mut pending: Vec<Vec<JoinStep>> = outgoing_joins(project, from, true)
        .into_iter()
        .map(|step| vec![step])
        .collect();
    while let Some(steps) = pending.pop() {
        let Some(last) = steps.last() else {
            continue;
        };
        if last.to == to {
            found.push(JoinPath { steps });
            continue;
        }
        if steps.len() == MAX_JOIN_STEPS {
            continue;
        }
        for step in outgoing_joins(project, &last.to, false) {
            let revisits = step.to == from
                || steps
                    .iter()
                    .any(|seen| seen.to == step.to || seen.entity == step.entity);
            if !revisits {
                let mut longer = steps.clone();
                longer.push(step);
                pending.push(longer);
            }
        }
    }
    found.sort_by_key(ToString::to_string);
    found
}
