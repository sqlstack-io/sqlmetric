//! Semantic model checks: entities, keys, dimensions and validity windows.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Entity, SemanticModel, SemanticProject};
use crate::ir::types::EntityKind;
use crate::validation::_helpers::columns::column_diagnostics;

/// Every model's broken entities, dimensions, time settings and column reads.
pub(crate) fn model_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for model in &project.semantic_models {
        let primaries: usize = model
            .entities
            .iter()
            .filter(|entity| entity.kind == EntityKind::Primary)
            .count();
        if primaries > 1 {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidEntity,
                format!(
                    "model \"{}\" has {primaries} primary entities; a model has at most one",
                    model.name
                ),
                Some(&model.origin),
            ));
        }
        for entity in &model.entities {
            diagnostics.extend(entity_diagnostics(project, model, entity));
        }
        for dimension in &model.dimensions {
            let what: String = format!("dimension \"{}\"", dimension.name);
            diagnostics.extend(column_diagnostics(
                model,
                &dimension.expr,
                (&what, &model.origin),
            ));
        }
        diagnostics.extend(time_diagnostics(model));
    }
    diagnostics
}

fn entity_diagnostics(
    project: &SemanticProject,
    model: &SemanticModel,
    entity: &Entity,
) -> Vec<Diagnostic> {
    let what: String = format!("entity \"{}\"", entity.name);
    let mut diagnostics: Vec<Diagnostic> = entity
        .key
        .iter()
        .flat_map(|key| column_diagnostics(model, key, (&what, &model.origin)))
        .collect();
    let mut problems: Vec<String> = Vec::new();
    if entity.kind == EntityKind::Natural && model.validity.is_none() {
        problems.push(format!(
            "natural entity \"{}\" needs the model's validity window: validity = {{ start = \"...\", end = \"...\" }}",
            entity.name
        ));
    }
    match join_targets(project, model, entity) {
        Ok(targets) => problems.extend(
            targets
                .into_iter()
                .filter_map(|target| arity_problem(entity, target)),
        ),
        Err(problem) => problems.push(problem),
    }
    diagnostics.extend(problems.into_iter().map(|problem| {
        Diagnostic::error(DiagnosticCode::InvalidEntity, problem, Some(&model.origin))
    }));
    diagnostics
}

/// The keys `entity` joins: its referenced model's key, or every other model's key of its name.
fn join_targets<'project>(
    project: &'project SemanticProject,
    model: &SemanticModel,
    entity: &Entity,
) -> Result<Vec<(&'project SemanticModel, &'project Entity)>, String> {
    let Some(referenced) = &entity.references else {
        if entity.kind != EntityKind::Foreign {
            return Ok(Vec::new());
        }
        return Ok(project
            .semantic_models
            .iter()
            .filter(|candidate| candidate.name != model.name)
            .flat_map(keys_of)
            .filter(|(_, key)| key.name == entity.name)
            .collect());
    };
    if entity.kind != EntityKind::Foreign {
        return Err(format!(
            "entity \"{}\" has references, which only a foreign entity takes",
            entity.name
        ));
    }
    let Some(target) = project
        .semantic_models
        .iter()
        .find(|candidate| candidate.name == *referenced)
    else {
        return Err(format!(
            "entity \"{}\" references model \"{referenced}\", which does not exist",
            entity.name
        ));
    };
    let keys: Vec<(&SemanticModel, &Entity)> = keys_of(target);
    let primary: Option<(&SemanticModel, &Entity)> = keys
        .iter()
        .copied()
        .find(|(_, key)| key.kind == EntityKind::Primary);
    match (primary, keys.as_slice()) {
        (Some(key), _) | (None, &[key]) => Ok(vec![key]),
        (None, []) => Err(format!(
            "entity \"{}\" references model \"{referenced}\", which has no primary, unique or natural entity to join",
            entity.name
        )),
        (None, _) => Err(format!(
            "entity \"{}\" references model \"{referenced}\", which has no primary entity and several unique or \
             natural ones; give it a primary entity",
            entity.name
        )),
    }
}

fn keys_of(model: &SemanticModel) -> Vec<(&SemanticModel, &Entity)> {
    model
        .entities
        .iter()
        .filter(|entity| entity.kind != EntityKind::Foreign)
        .map(|entity| (model, entity))
        .collect()
}

fn arity_problem(entity: &Entity, (target, key): (&SemanticModel, &Entity)) -> Option<String> {
    (key.key.len() != entity.key.len()).then(|| {
        format!(
            "entity \"{}\" has {} key columns, but \"{}\" in model \"{}\" has {}",
            entity.name,
            entity.key.len(),
            key.name,
            target.name,
            key.key.len()
        )
    })
}

fn time_diagnostics(model: &SemanticModel) -> Vec<Diagnostic> {
    let is_time = |name: &str| {
        model
            .dimensions
            .iter()
            .any(|dimension| dimension.name == name && dimension.time_granularity.is_some())
    };
    let mut problems: Vec<String> = Vec::new();
    if let Some(default) = &model.default_time_dimension
        && !is_time(default)
    {
        problems.push(format!(
            "default_time_dimension \"{default}\" is not a time dimension of model \"{}\"",
            model.name
        ));
    }
    if let Some(validity) = &model.validity {
        for (bound, name) in [("start", &validity.start), ("end", &validity.end)] {
            if !is_time(name) {
                problems.push(format!(
                    "validity {bound} \"{name}\" is not a time dimension of model \"{}\"",
                    model.name
                ));
            }
        }
        if !model
            .entities
            .iter()
            .any(|entity| entity.kind == EntityKind::Natural)
        {
            problems.push(format!(
                "model \"{}\" has a validity window but no natural entity to join it on",
                model.name
            ));
        }
    }
    problems
        .into_iter()
        .map(|problem| Diagnostic::error(DiagnosticCode::InvalidTime, problem, Some(&model.origin)))
        .collect()
}
