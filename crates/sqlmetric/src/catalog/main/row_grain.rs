//! `row_grain`: the rows of a semantic view read one by one, and the metrics each row has a value of.

use crate::catalog::_helpers::row_counts::{counts_rows, suggestion};
use crate::catalog::models::RowGrain;
use crate::ir::models::{
    AggregateMetric, Metric, MetricDefinition, SemanticModel, SemanticProject, SemanticView,
};
use crate::ir::types::{Aggregation, EntityKind, QueryFilters};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The rows of `view` read one by one: one per row of the one model all its metrics read, keyed by that model's primary entity, after the view's default filters and rls rules. A metric has a value on a row when a sum of those values is its value over the rows, or its own aggregate of them is: a `sum`, `sum_boolean` or `count`, a `count_distinct` of the primary key, a `min`, `max` or `average`, read without a time shift, grain change, time spine fill or other query filters, on rows its own filters keep. The rest, such as a `count_distinct` of another column, a median, a ratio or a time offset, have no value on a row. Read beside them, its first metric counting its model's rows, as `row_count_metric` judges one, keeps a group for every row the view keeps, even a row no metric's own filters keep, so its several such metrics, ambiguous for `COUNT(*)`, are not for its rows. Refused when the view's metrics read more than one model, or a model with no primary entity, since then a row is no row of one model, or when it has no metric counting its rows.
pub fn row_grain(project: &SemanticProject, view: &SemanticView) -> Result<RowGrain, String> {
    let mut models: Vec<String> = Vec::new();
    for reference in &view.metrics {
        let metric: &Metric = resolve_metric(project, reference, None).ok_or_else(|| {
            format!(
                "metric \"{reference}\" of view \"{}\" is not defined",
                view.name
            )
        })?;
        for model in metric_models(project, metric) {
            if !models.contains(&model) {
                models.push(model);
            }
        }
    }
    let model: &SemanticModel = match models.as_slice() {
        [only] => project
            .semantic_models
            .iter()
            .find(|model| model.name == *only)
            .ok_or_else(|| format!("model \"{only}\" is not defined"))?,
        _ => {
            return Err(format!(
                "semantic view \"{}\" has no single row grain, since its metrics read the models {}; select SUM of its metrics grouped by its dimensions",
                view.name,
                models
                    .iter()
                    .map(|model| format!("\"{model}\""))
                    .collect::<Vec<String>>()
                    .join(", ")
            ));
        }
    };
    let entity: &str = model
        .entities
        .iter()
        .find(|entity| entity.kind == EntityKind::Primary)
        .map(|entity| entity.name.as_str())
        .ok_or_else(|| {
            format!(
                "semantic view \"{}\" has no single row grain, since its model \"{}\" has no primary entity; select SUM of its metrics grouped by its dimensions",
                view.name, model.name
            )
        })?;
    let metrics: Vec<String> = view
        .metrics
        .iter()
        .filter(|reference| {
            resolve_metric(project, reference, None)
                .is_some_and(|metric| row_value(project, model, metric))
        })
        .cloned()
        .collect();
    let counted: String = view
        .metrics
        .iter()
        .find(|reference| {
            resolve_metric(project, reference, None)
                .is_some_and(|metric| counts_rows(project, metric))
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "semantic view \"{}\" has no metric that counts its rows, so its rows are not read one by one; add to the view {}",
                view.name,
                suggestion(project, view)
            )
        })?;
    Ok(RowGrain {
        entity: entity.to_owned(),
        metrics,
        counted,
    })
}

/// Whether `metric` has a value on each row of `model`, as `row_grain` says, following each stage that only adds filters to the metric it reads.
fn row_value(project: &SemanticProject, model: &SemanticModel, metric: &Metric) -> bool {
    let mut metric: &Metric = metric;
    for _ in 0..=project.metrics.len() {
        let plain: bool = metric.stage.time_shift.is_none()
            && metric.stage.grain.is_none()
            && metric.stage.fill.is_none()
            && metric.stage.query_filters == QueryFilters::Keep;
        if !plain {
            return false;
        }
        match &metric.definition {
            MetricDefinition::Aggregate(AggregateMetric {
                agg,
                expr,
                non_additive: None,
                ..
            }) if metric.model.as_deref() == Some(model.name.as_str()) => {
                return match agg {
                    Aggregation::Sum
                    | Aggregation::SumBoolean
                    | Aggregation::Count
                    | Aggregation::Min
                    | Aggregation::Max
                    | Aggregation::Average => true,
                    Aggregation::CountDistinct => primary_key(model, expr),
                    _ => false,
                };
            }
            MetricDefinition::Stage { metric: input } => {
                match resolve_metric(project, input, metric.model.as_deref()) {
                    Some(next) => metric = next,
                    None => return false,
                }
            }
            _ => return false,
        }
    }
    false
}

/// Whether `expr` is the one expression of `model`'s primary key, whose distinct count on a row is 1.
fn primary_key(model: &SemanticModel, expr: &str) -> bool {
    model.entities.iter().any(|entity| {
        entity.kind == EntityKind::Primary
            && matches!(entity.key.as_slice(), [key] if key.trim() == expr.trim())
    })
}
