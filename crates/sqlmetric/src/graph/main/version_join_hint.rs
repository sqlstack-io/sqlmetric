//! `version_join_hint`: why a model cannot join the versions of its own key, and how to let it.

use crate::ir::models::{SemanticModel, SemanticProject};
use crate::ir::types::EntityKind;

/// The fix when `home` is keyed by an entity `model` keeps versions of, reached directly by `entity_path`, without a default time.
pub fn version_join_hint(
    project: &SemanticProject,
    (home, model): (&str, &str),
    entity_path: &[String],
) -> Option<String> {
    let source: &SemanticModel = model_named(project, home)?;
    let target: &SemanticModel = model_named(project, model)?;
    if source.default_time_dimension.is_some() {
        return None;
    }
    let entity: &str = source
        .entities
        .iter()
        .filter(|entity| matches!(entity.kind, EntityKind::Primary | EntityKind::Unique))
        .map(|entity| entity.name.as_str())
        .find(|name| has_versions_of(target, name))?;
    if !(entity_path.is_empty() || entity_path == [entity]) {
        return None;
    }
    let example: &str = source
        .dimensions
        .iter()
        .find(|dimension| dimension.time_granularity.is_some())
        .map_or("<a time dimension>", |dimension| dimension.name.as_str());
    Some(format!(
        "model \"{model}\" keeps versions of entity \"{entity}\", and model \"{home}\" has no \
         default_time_dimension to pick the version valid at each row's time; set \
         default_time_dimension = \"{example}\" on model \"{home}\" (in MetricFlow, \
         defaults: agg_time_dimension: {example})"
    ))
}

/// The semantic model named `name`.
fn model_named<'project>(
    project: &'project SemanticProject,
    name: &str,
) -> Option<&'project SemanticModel> {
    project
        .semantic_models
        .iter()
        .find(|model| model.name == name)
}

/// Whether `model` keys rows by versions of entity `name`.
fn has_versions_of(model: &SemanticModel, name: &str) -> bool {
    model
        .entities
        .iter()
        .any(|entity| entity.name == name && entity.kind == EntityKind::Natural)
}
