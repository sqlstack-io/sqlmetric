//! The joins out of one model.

use crate::graph::models::JoinStep;
use crate::ir::models::SemanticProject;
use crate::ir::types::EntityKind;

/// The many-to-one joins out of `model`: foreign to a key or role, key to key, and, from a path's `first` model, key to versions when timed.
pub(crate) fn outgoing_joins(project: &SemanticProject, model: &str, first: bool) -> Vec<JoinStep> {
    let Some(source) = project
        .semantic_models
        .iter()
        .find(|candidate| candidate.name == model)
    else {
        return Vec::new();
    };
    let timed: bool = first && source.default_time_dimension.is_some();
    let mut steps: Vec<JoinStep> = Vec::new();
    for entity in &source.entities {
        if entity.kind == EntityKind::Natural {
            continue;
        }
        for target in &project.semantic_models {
            if target.name == source.name {
                continue;
            }
            let joins = match &entity.references {
                Some(referenced) => *referenced == target.name,
                None => target.entities.iter().any(|candidate| {
                    candidate.name == entity.name && joins_key(entity.kind, candidate.kind, timed)
                }),
            };
            if joins {
                steps.push(JoinStep {
                    from: source.name.clone(),
                    entity: entity.name.clone(),
                    to: target.name.clone(),
                });
            }
        }
    }
    steps
}

/// Whether an entity of kind `from` joins a key of kind `to` without fanning out, `timed` when the row has a time.
fn joins_key(from: EntityKind, to: EntityKind, timed: bool) -> bool {
    let picks_a_version: bool = timed
        && matches!(
            (from, to),
            (
                EntityKind::Primary | EntityKind::Unique,
                EntityKind::Natural
            )
        );
    picks_a_version
        || matches!(
            (from, to),
            (
                EntityKind::Foreign,
                EntityKind::Primary | EntityKind::Unique | EntityKind::Natural
            ) | (
                EntityKind::Primary | EntityKind::Unique,
                EntityKind::Primary | EntityKind::Unique
            )
        )
}
