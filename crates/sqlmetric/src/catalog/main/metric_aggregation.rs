//! `metric_aggregation`: the aggregation a metric applies to its model's rows.

use crate::ir::models::{AggregateMetric, Metric, MetricDefinition, SemanticProject};
use crate::ir::types::Aggregation;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The aggregation the metric `reference`, as a view lists it, applies to its model's rows, such as `Aggregation::Max` for a `max` metric. A stage reading one other metric without a time shift or grain change, as a MetricFlow simple metric reads its measure, applies that metric's aggregation, whatever filters or fill it adds. `None` for a metric computed from other metrics, such as a ratio, derived or conversion metric, for a shifted or regrained stage, or for a name no metric has.
pub fn metric_aggregation(project: &SemanticProject, reference: &str) -> Option<Aggregation> {
    let mut metric: &Metric = resolve_metric(project, reference, None)?;
    for _ in 0..=project.metrics.len() {
        match &metric.definition {
            MetricDefinition::Aggregate(AggregateMetric { agg, .. }) => return Some(*agg),
            MetricDefinition::Stage { metric: input }
                if metric.stage.time_shift.is_none() && metric.stage.grain.is_none() =>
            {
                metric = resolve_metric(project, input, metric.model.as_deref())?;
            }
            _ => return None,
        }
    }
    None
}
