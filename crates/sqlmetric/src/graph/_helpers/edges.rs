//! The joins out of one model.

use crate::graph::models::JoinStep;
use crate::ir::models::SemanticProject;
use crate::ir::types::EntityKind;

/// The many-to-one joins out of `model`: foreign to any key of its name or role, primary or unique one to one.
pub(crate) fn outgoing_joins(project: &SemanticProject, model: &str) -> Vec<JoinStep> {
    let Some(source) = project
        .semantic_models
        .iter()
        .find(|candidate| candidate.name == model)
    else {
        return Vec::new();
    };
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
                    candidate.name == entity.name && joins_key(entity.kind, candidate.kind)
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

/// Whether an entity of kind `from` joins a key of kind `to` without fanning out.
fn joins_key(from: EntityKind, to: EntityKind) -> bool {
    matches!(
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
