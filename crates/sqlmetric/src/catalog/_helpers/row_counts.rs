//! How a view's `COUNT(*)` finds the metric counting its rows, and what to add when it has none.

use crate::catalog::constants::ROW_COUNT_SUMMAND;
use crate::ir::models::{AggregateMetric, Metric, MetricDefinition, SemanticProject, SemanticView};
use crate::ir::types::{Aggregation, EntityKind, QueryFilters};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;

/// Whether `metric` counts the rows of its own model, read over the query's own grain, time window and filters: `count` or `count_distinct` of its model's one primary key, as written, `sum` of `1`, or `count` of an integer or quoted text, which no row leaves NULL.
pub(crate) fn counts_rows(project: &SemanticProject, metric: &Metric) -> bool {
    let MetricDefinition::Aggregate(AggregateMetric {
        agg,
        expr,
        non_additive: None,
        ..
    }) = &metric.definition
    else {
        return false;
    };
    let plain: bool = metric.model.is_some()
        && metric.stage.grain.is_none()
        && metric.stage.time_shift.is_none()
        && metric.stage.fill.is_none()
        && metric.stage.query_filters == QueryFilters::Keep;
    let expr: &str = expr.trim();
    let counted: bool = match agg {
        Aggregation::Sum => expr == ROW_COUNT_SUMMAND,
        Aggregation::Count => constant(expr) || primary_key(project, metric, expr),
        Aggregation::CountDistinct => primary_key(project, metric, expr),
        _ => false,
    };
    plain && counted
}

/// Whether `expr` is an unsigned integer or one quoted text, whose only quotes inside are doubled, a value no row leaves NULL; `'#' || sku || '#'` is not; a float's text, such as `inf`, may name a column.
fn constant(expr: &str) -> bool {
    let inner: Option<&str> = expr
        .strip_prefix('\'')
        .and_then(|rest| rest.strip_suffix('\''));
    let quoted: bool = match inner {
        Some(text) => !text.replace("''", "").contains('\''),
        None => false,
    };
    match expr.parse::<u64>() {
        Ok(_) => true,
        Err(_) => quoted,
    }
}

/// Whether `expr` is the one expression of the primary key of `metric`'s model.
fn primary_key(project: &SemanticProject, metric: &Metric, expr: &str) -> bool {
    project
        .semantic_models
        .iter()
        .find(|model| metric.model.as_deref() == Some(model.name.as_str()))
        .is_some_and(|model| {
            model.entities.iter().any(|entity| {
                entity.kind == EntityKind::Primary
                    && matches!(entity.key.as_slice(), [key] if key.trim() == expr)
            })
        })
}

/// What a view without a row count could add: a metric counting the rows of the first model its metrics read, such as `order_count` counting `order_id` of `orders` when that model's primary key is one expression, else a `sum` of `1`.
pub(crate) fn suggestion(project: &SemanticProject, view: &SemanticView) -> String {
    let models: Vec<String> = view
        .metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .flat_map(|metric| metric_models(project, metric))
        .collect();
    let Some(model) = models.first() else {
        return "a metric counting the rows of one of its models, such as one with agg sum over 1"
            .to_owned();
    };
    match single_primary_key(project, model) {
        Some((model, entity, key)) => format!(
            "a metric counting the rows of model \"{model}\", such as {entity}_count with agg count over {key}, or one with agg sum over 1"
        ),
        None => format!(
            "a metric counting the rows of model \"{model}\", such as one with agg sum over 1"
        ),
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
