//! Measures, which a manifest also lists again as the simple metrics migrated from them.

use crate::ir::models::Metric;
use crate::metricflow::models::MfSemanticModel;

/// Each measure of `model`, by name, with the model's name.
pub(crate) fn model_measures(model: &MfSemanticModel) -> Vec<(String, String)> {
    model
        .measures
        .iter()
        .flatten()
        .map(|measure| (measure.name.clone(), model.name.clone()))
        .collect()
}

/// Whether `metrics` already holds `candidate` as a hidden base metric.
pub(crate) fn is_defined(metrics: &[Metric], candidate: &Metric) -> bool {
    metrics.iter().any(|seen| is_same_base(seen, candidate))
}

/// Whether `a` and `b` are the same hidden base metric, as a measure and the simple metric migrated from it are.
fn is_same_base(a: &Metric, b: &Metric) -> bool {
    a.model.is_some()
        && a.model == b.model
        && a.name == b.name
        && a.definition == b.definition
        && a.filters == b.filters
}
