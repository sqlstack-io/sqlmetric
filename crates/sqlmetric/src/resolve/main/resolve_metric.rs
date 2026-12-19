//! `resolve_metric`: the metric a reference names.

use crate::ir::models::{Metric, SemanticProject};

/// The metric `reference` names: `orders.revenue`, or a bare name of `model`'s metrics, then the project's.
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
    in_model.or_else(|| {
        project
            .metrics
            .iter()
            .find(|metric| metric.name == reference && metric.model.is_none())
    })
}
