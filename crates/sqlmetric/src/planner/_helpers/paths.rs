//! The one join path a dimension is read through.

use crate::diagnostics::types::DiagnosticCode;
use crate::graph::main::join_paths::join_paths;
use crate::graph::main::model_joins::model_joins;
use crate::graph::main::version_join_hint::version_join_hint;
use crate::graph::models::{JoinPath, JoinStep};
use crate::ir::models::SemanticProject;

/// The joins from `home` to `model`, following `entity_path` when it names one; none when they are the same model.
pub(crate) fn join_steps(
    project: &SemanticProject,
    (home, model): (&str, &str),
    entity_path: &[String],
    reference: &str,
) -> Result<Vec<JoinStep>, (DiagnosticCode, String)> {
    if home == model {
        return Ok(Vec::new());
    }
    let paths: Vec<JoinPath> = if entity_path.is_empty() {
        join_paths(project, home, model)
    } else {
        entity_paths(project, home, entity_path)
            .into_iter()
            .filter(|steps| steps.last().is_some_and(|step| step.to == model))
            .map(|steps| JoinPath { steps })
            .collect()
    };
    match <[JoinPath; 1]>::try_from(paths) {
        Ok([path]) => Ok(path.steps),
        Err(paths) if paths.is_empty() => {
            let message: String = format!(
                "no join path from model \"{home}\" to model \"{model}\" for \"{reference}\""
            );
            Err((
                DiagnosticCode::NoJoinPath,
                match version_join_hint(project, (home, model), entity_path) {
                    Some(hint) => format!("{message}: {hint}"),
                    None => message,
                },
            ))
        }
        Err(paths) => {
            let listed: Vec<String> = paths.iter().map(ToString::to_string).collect();
            Err((
                DiagnosticCode::AmbiguousJoinPath,
                format!(
                    "\"{reference}\" is reachable from model \"{home}\" by {} join paths: {}",
                    paths.len(),
                    listed.join("; ")
                ),
            ))
        }
    }
}

/// Every chain of joins from `home` that joins on the entities of `entity_path` in order.
fn entity_paths(
    project: &SemanticProject,
    home: &str,
    entity_path: &[String],
) -> Vec<Vec<JoinStep>> {
    let mut chains: Vec<Vec<JoinStep>> = vec![Vec::new()];
    for entity in entity_path {
        let mut longer: Vec<Vec<JoinStep>> = Vec::new();
        for chain in chains {
            let from: &str = chain.last().map_or(home, |step| step.to.as_str());
            for step in model_joins(project, from, chain.is_empty()) {
                if step.entity == *entity {
                    let mut extended: Vec<JoinStep> = chain.clone();
                    extended.push(step);
                    longer.push(extended);
                }
            }
        }
        chains = longer;
    }
    chains
}
