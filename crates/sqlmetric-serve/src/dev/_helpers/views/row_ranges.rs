//! The metrics a semantic view's `MIN` and `MAX` of another metric read: the range of that metric's values on the view's rows.

use std::sync::Arc;

use sqlmetric::ir::models::{
    Metric, MetricDefinition, SemanticProject, SemanticView, StageModifiers,
};
use sqlmetric::ir::types::{Aggregation, Grain};
use sqlmetric::resolve::main::resolve_metric::resolve_metric;

/// A range a view offers: the view's metric, whether its largest value rather than its smallest, and the hidden metric computing it.
pub(crate) type OfferedRange = (String, bool, String);

/// Each metric of `view` with a value on each of its rows, as `sqlmetric::row_grain` finds them, and the name a filter reads that value by, `<entity>__<metric>` per the grain's primary entity, such as `order__orders.revenue`; none when the view has no single row grain.
pub(crate) fn row_filters(project: &SemanticProject, view: &SemanticView) -> Vec<(String, String)> {
    let Ok(grain) = sqlmetric::row_grain(project, view) else {
        return Vec::new();
    };
    grain
        .metrics
        .iter()
        .map(|metric| (metric.clone(), format!("{}__{metric}", grain.entity)))
        .collect()
}

/// `project` with `view` also offering, for each metric with a value on each of its rows as `sqlmetric::row_grain` finds them, the smallest of those values unless the metric is a `min` itself, and the largest unless it is a `max`: each a hidden metric, `min(revenue)` or `max(revenue)` in the metric's model, reading the metric per row of the grain's primary entity and aggregating those values back with `min` or `max`, so a row the metric's own filter drops is left out as PostgreSQL's `MIN` leaves out NULL; with the ranges offered. `project` unchanged, with none, when the view has no single row grain.
pub(crate) fn ranged_project(
    project: &Arc<SemanticProject>,
    view: &SemanticView,
) -> (Arc<SemanticProject>, Vec<OfferedRange>) {
    let Ok(grain) = sqlmetric::row_grain(project, view) else {
        return (Arc::clone(project), Vec::new());
    };
    let mut extended: SemanticProject = (**project).clone();
    let mut ranges: Vec<OfferedRange> = Vec::new();
    let sides = [
        (false, Aggregation::Min, "min"),
        (true, Aggregation::Max, "max"),
    ];
    for (reference, metric) in grain
        .metrics
        .iter()
        .filter_map(|reference| Some((reference, resolve_metric(project, reference, None)?)))
    {
        let own: Option<Aggregation> = sqlmetric::metric_aggregation(project, reference);
        for (largest, agg, label) in sides.iter().filter(|(_, agg, _)| own != Some(*agg)) {
            let range: Metric = range_metric(metric, reference, (&grain.entity, *agg, label));
            ranges.push((
                reference.clone(),
                *largest,
                match &range.model {
                    Some(model) => format!("{model}.{}", range.name),
                    None => range.name.clone(),
                },
            ));
            extended.metrics.push(range);
        }
    }
    for each in &mut extended.views {
        if each.name == view.name {
            each.metrics
                .extend(ranges.iter().map(|(_, _, reads)| reads.clone()));
        }
    }
    (Arc::new(extended), ranges)
}

/// The hidden metric `<label>(<name>)` beside `metric`, which `reference` names: `metric` grouped by the query's dimensions and `entity`, then aggregated back with `agg`.
fn range_metric(
    metric: &Metric,
    reference: &str,
    (entity, agg, label): (&str, Aggregation, &str),
) -> Metric {
    Metric {
        name: format!("{label}({})", metric.name),
        model: metric.model.clone(),
        label: None,
        description: None,
        definition: MetricDefinition::Stage {
            metric: reference.to_owned(),
        },
        filters: Vec::new(),
        stage: StageModifiers {
            grain: Some(Grain::Include {
                dimensions: vec![entity.to_owned()],
                agg,
            }),
            ..StageModifiers::default()
        },
        hidden: true,
        time_granularity: None,
        origin: metric.origin.clone(),
    }
}
