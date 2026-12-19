//! The three ways a dimension reference names its model.

use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{Entity, SemanticModel, SemanticProject};
use crate::ir::types::{EntityKind, Granularity};

/// `ordered_at__month` split into `ordered_at` and its granularity; full words only.
pub(crate) fn split_granularity(reference: &str) -> (&str, Option<Granularity>) {
    if let Some((base, suffix)) = reference.rsplit_once("__")
        && suffix.len() > 1
        && let Some(granularity) = parse_granularity(suffix)
    {
        return (base, Some(granularity));
    }
    (reference, None)
}

/// The model `model.name` names, when it has a dimension or entity `name`.
pub(crate) fn qualified_target<'project>(
    project: &'project SemanticProject,
    model: &str,
    name: &str,
) -> Result<&'project SemanticModel, String> {
    let Some(found) = find_model(project, model) else {
        return Err(format!(
            "\"{model}.{name}\" names model \"{model}\", which does not exist"
        ));
    };
    if !has_attribute(found, name) {
        return Err(format!(
            "\"{model}.{name}\": model \"{model}\" has no dimension or entity \"{name}\""
        ));
    }
    Ok(found)
}

/// The one model keyed by the path's last entity, or playing its role, that has `name`.
pub(crate) fn entity_path_target<'project>(
    project: &'project SemanticProject,
    entities: &[String],
    name: &str,
) -> Result<&'project SemanticModel, String> {
    let entity: &str = entities.last().map_or("", String::as_str);
    let reference: String = format!("{}__{name}", entities.join("__"));
    let role_targets: Vec<&str> = project
        .semantic_models
        .iter()
        .flat_map(|model| &model.entities)
        .filter(|candidate| candidate.name == entity)
        .filter_map(|candidate| candidate.references.as_deref())
        .collect();
    let candidates: Vec<&SemanticModel> = project
        .semantic_models
        .iter()
        .filter(|model| is_keyed_by(model, entity) || role_targets.contains(&model.name.as_str()))
        .filter(|model| has_attribute(model, name))
        .collect();
    match candidates.as_slice() {
        [model] => Ok(model),
        [] => Err(format!(
            "\"{reference}\": no model keyed by entity \"{entity}\" has a dimension \"{name}\""
        )),
        _ => Err(format!(
            "\"{reference}\": {} are all keyed by entity \"{entity}\" and have \"{name}\"",
            describe_models(&candidates)
        )),
    }
}

/// The one home model with a dimension or entity `name`.
pub(crate) fn bare_target<'project>(
    project: &'project SemanticProject,
    name: &str,
    home: &[&str],
) -> Result<&'project SemanticModel, String> {
    let candidates: Vec<&SemanticModel> = home
        .iter()
        .filter_map(|model| find_model(project, model))
        .filter(|model| has_attribute(model, name))
        .collect();
    match candidates.as_slice() {
        [model] => Ok(model),
        [] => {
            let searched: Vec<&SemanticModel> = home
                .iter()
                .filter_map(|model| find_model(project, model))
                .collect();
            Err(format!(
                "no dimension \"{name}\" in {}",
                describe_models(&searched)
            ))
        }
        _ => Err(format!(
            "\"{name}\" is a dimension of {}; qualify it with its model",
            describe_models(&candidates)
        )),
    }
}

fn find_model<'project>(
    project: &'project SemanticProject,
    name: &str,
) -> Option<&'project SemanticModel> {
    project
        .semantic_models
        .iter()
        .find(|model| model.name == name)
}

fn has_attribute(model: &SemanticModel, name: &str) -> bool {
    model
        .dimensions
        .iter()
        .any(|dimension| dimension.name == name)
        || model.entities.iter().any(|entity| entity.name == name)
}

fn is_keyed_by(model: &SemanticModel, entity: &str) -> bool {
    model
        .entities
        .iter()
        .any(|candidate: &Entity| candidate.name == entity && candidate.kind != EntityKind::Foreign)
}

fn describe_models(models: &[&SemanticModel]) -> String {
    match models {
        [] => "no model".to_owned(),
        [one] => format!("model \"{}\"", one.name),
        many => {
            let names: Vec<String> = many
                .iter()
                .map(|model| format!("\"{}\"", model.name))
                .collect();
            format!("models {}", names.join(", "))
        }
    }
}
