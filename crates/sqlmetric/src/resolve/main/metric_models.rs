//! `metric_models`: the semantic models a metric's base metrics aggregate.

use crate::ir::models::{Metric, SemanticProject};
use crate::resolve::main::base_metrics::base_metrics;

/// The models `metric`'s base metrics belong to, in first-read order, skipping unresolved inputs.
pub fn metric_models(project: &SemanticProject, metric: &Metric) -> Vec<String> {
    let mut models: Vec<String> = Vec::new();
    for model in base_metrics(project, metric)
        .into_iter()
        .filter_map(|base| base.model.as_ref())
    {
        if !models.contains(model) {
            models.push(model.clone());
        }
    }
    models
}
