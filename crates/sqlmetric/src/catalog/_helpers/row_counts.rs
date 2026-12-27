//! How a view's `COUNT(*)` finds the metric counting its rows, and what to add when it has none.

use crate::ir::models::{AggregateMetric, Metric, MetricDefinition, SemanticProject, SemanticView};
use crate::ir::types::{Aggregation, EntityKind};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;

/// Whether `metric` counts the rows of its own model: `count` or `count_distinct` of its model's one primary key, as written, read over the query's own grain and time window.
pub(crate) fn counts_rows(project: &SemanticProject, metric: &Metric) -> bool {
    let MetricDefinition::Aggregate(AggregateMetric {
        agg: Aggregation::Count | Aggregation::CountDistinct,
        expr,
        non_additive: None,
        ..
    }) = &metric.definition
    else {
        return false;
    };
    let plain: bool = metric.stage.grain.is_none()
        && metric.stage.time_shift.is_none()
        && metric.stage.fill.is_none();
    plain
        && project
            .semantic_models
            .iter()
            .find(|model| metric.model.as_deref() == Some(model.name.as_str()))
            .is_some_and(|model| {
                model.entities.iter().any(|entity| {
                    entity.kind == EntityKind::Primary
                        && matches!(entity.key.as_slice(), [key] if key.trim() == expr.trim())
                })
            })
}

/// What a view without a row count could add: a count of the primary key of the first model its metrics read that has a key of one expression, named after that key's entity, such as `order_count` counting `order_id` of `orders`.
pub(crate) fn suggestion(project: &SemanticProject, view: &SemanticView) -> String {
    let keyed = view
        .metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .flat_map(|metric| metric_models(project, metric))
        .find_map(|model| single_primary_key(project, &model));
    match keyed {
        Some((model, entity, key)) => format!(
            "a metric counting the primary key of model \"{model}\", such as {entity}_count with agg count over {key}"
        ),
        None => "a metric counting the primary key of one of its models".to_owned(),
    }
}

/// The model `name`, with the name and expression of its primary entity, when that entity's key is one expression.
fn single_primary_key(project: &SemanticProject, name: &str) -> Option<(String, String, String)> {
    let model = project
        .semantic_models
        .iter()
        .find(|model| model.name == name)?;
    model
        .entities
        .iter()
        .filter(|entity| entity.kind == EntityKind::Primary)
        .find_map(|entity| match entity.key.as_slice() {
            [key] => Some((name.to_owned(), entity.name.clone(), key.clone())),
            _ => None,
        })
}
