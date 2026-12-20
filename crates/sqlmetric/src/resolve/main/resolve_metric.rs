//! `resolve_metric`: the metric a reference names.

use crate::ir::models::{Metric, SemanticProject};
use crate::ir::types::ProjectFormat;

/// The metric `reference` names: `orders.revenue`, or a bare name of `model`'s metrics, then the project's, then, outside a model in SQLBuild's format, the one model metric of that name.
pub fn resolve_metric<'project>(
    project: &'project SemanticProject,
    reference: &str,
    model: Option<&str>,
) -> Option<&'project Metric> {
    if let Some((owner, name)) = reference.rsplit_once('.') {
        return project
            .metrics
            .iter()
            .find(|metric| metric.name == name && metric.model.as_deref() == Some(owner));
    }
    let in_model = model.and_then(|model| {
        project
            .metrics
            .iter()
            .find(|metric| metric.name == reference && metric.model.as_deref() == Some(model))
    });
    in_model
        .or_else(|| {
            project
                .metrics
                .iter()
                .find(|metric| metric.name == reference && metric.model.is_none())
        })
        .or_else(|| {
            model
                .is_none()
                .then(|| only_model_metric(project, reference))
                .flatten()
        })
}

/// In SQLBuild's format, the model metric named `name` when exactly one model declares one.
fn only_model_metric<'project>(
    project: &'project SemanticProject,
    name: &str,
) -> Option<&'project Metric> {
    if project.format != ProjectFormat::SqlBuild {
        return None;
    }
    let mut named = project
        .metrics
        .iter()
        .filter(|metric| metric.name == name && metric.model.is_some());
    match (named.next(), named.next()) {
        (Some(metric), None) => Some(metric),
        _ => None,
    }
}
