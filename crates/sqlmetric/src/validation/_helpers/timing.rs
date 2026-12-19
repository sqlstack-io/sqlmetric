//! Which metrics have a time to put on `metric_time` or shift.

use crate::ir::models::{Metric, MetricDefinition, SemanticProject};
use crate::resolve::main::base_metrics::base_metrics;

/// The base metrics of `metrics` with no time dimension of their own or of their model, by `model.metric`.
pub(crate) fn untimed_metrics<'project>(
    project: &'project SemanticProject,
    metrics: &[&'project Metric],
) -> Vec<String> {
    let mut untimed: Vec<String> = Vec::new();
    for base in metrics
        .iter()
        .flat_map(|metric| base_metrics(project, metric))
    {
        let name: String = format!(
            "{}.{}",
            base.model.as_deref().unwrap_or_default(),
            base.name
        );
        if !is_timed(project, base) && !untimed.contains(&name) {
            untimed.push(name);
        }
    }
    untimed
}

fn is_timed(project: &SemanticProject, metric: &Metric) -> bool {
    let own: bool = matches!(&metric.definition, MetricDefinition::Aggregate(aggregate) if aggregate.time_dimension.is_some());
    let model_default: bool = project.semantic_models.iter().any(|model| {
        Some(model.name.as_str()) == metric.model.as_deref()
            && model.default_time_dimension.is_some()
    });
    own || model_default
}
