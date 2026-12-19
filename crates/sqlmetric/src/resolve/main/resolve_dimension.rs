//! `resolve_dimension`: the dimension a reference names.

use crate::ir::models::{SemanticModel, SemanticProject};
use crate::ir::types::Granularity;
use crate::resolve::_helpers::dimension_styles::{
    bare_target, entity_path_target, qualified_target, split_granularity,
};
use crate::resolve::constants::METRIC_TIME;
use crate::resolve::models::DimensionTarget;

/// The dimension `reference` names, read from metrics of the `home` models, or why none does.
pub fn resolve_dimension(
    project: &SemanticProject,
    reference: &str,
    home: &[&str],
) -> Result<DimensionTarget, String> {
    let (base, granularity): (&str, Option<Granularity>) = split_granularity(reference);
    if base == METRIC_TIME {
        return Ok(DimensionTarget::MetricTime { granularity });
    }
    let (model, name, entity_path): (&SemanticModel, &str, Vec<String>) =
        if let Some((model, name)) = base.rsplit_once('.') {
            (qualified_target(project, model, name)?, name, Vec::new())
        } else if let Some((path, name)) = base.rsplit_once("__") {
            let entities: Vec<String> = path.split("__").map(str::to_owned).collect();
            (
                entity_path_target(project, &entities, name)?,
                name,
                entities,
            )
        } else {
            (bare_target(project, base, home)?, base, Vec::new())
        };
    let is_time: bool = model
        .dimensions
        .iter()
        .any(|dimension| dimension.name == name && dimension.time_granularity.is_some());
    if granularity.is_some() && !is_time {
        return Err(format!(
            "\"{reference}\" sets a granularity on \"{name}\", which is not a time dimension"
        ));
    }
    Ok(DimensionTarget::Model {
        model: model.name.clone(),
        name: name.to_owned(),
        entity_path,
        granularity,
    })
}
