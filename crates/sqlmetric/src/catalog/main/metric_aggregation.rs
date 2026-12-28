//! `metric_aggregation`: the aggregation a metric applies to its model's rows.

use crate::ir::models::{AggregateMetric, MetricDefinition, SemanticProject};
use crate::ir::types::Aggregation;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The aggregation the metric `reference`, as a view lists it, applies to its model's rows, such as `Aggregation::Max` for a `max` metric; `None` for a metric computed from other metrics, such as a ratio, derived or conversion metric, or for a name no metric has.
pub fn metric_aggregation(project: &SemanticProject, reference: &str) -> Option<Aggregation> {
    match &resolve_metric(project, reference, None)?.definition {
        MetricDefinition::Aggregate(AggregateMetric { agg, .. }) => Some(*agg),
        _ => None,
    }
}
