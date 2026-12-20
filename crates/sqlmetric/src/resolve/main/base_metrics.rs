//! `base_metrics`: the aggregate metrics a metric reads, directly or through other metrics.

use crate::ir::models::{Metric, MetricDefinition, SemanticProject};
use crate::resolve::main::metric_inputs::metric_inputs;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The aggregate metrics whose rows `metric` reports on, once each in first-read order, skipping unresolved inputs; a conversion reports on its base metric's rows.
pub fn base_metrics<'project>(
    project: &'project SemanticProject,
    metric: &'project Metric,
) -> Vec<&'project Metric> {
    let mut bases: Vec<&Metric> = Vec::new();
    let mut visited: Vec<(Option<String>, String)> = Vec::new();
    let mut pending: Vec<&Metric> = vec![metric];
    while let Some(current) = pending.pop() {
        let key = (current.model.clone(), current.name.clone());
        if visited.contains(&key) {
            continue;
        }
        visited.push(key);
        if let MetricDefinition::Aggregate(_) = current.definition {
            bases.push(current);
            continue;
        }
        let inputs: Vec<String> = match &current.definition {
            MetricDefinition::Conversion(conversion) => vec![conversion.base.clone()],
            _ => metric_inputs(current).unwrap_or_default(),
        };
        for input in inputs.iter().rev() {
            if let Some(resolved) = resolve_metric(project, input, current.model.as_deref()) {
                pending.push(resolved);
            }
        }
    }
    bases
}
