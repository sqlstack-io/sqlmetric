//! The tree of metrics each query metric reads, down to the aggregate metrics at its leaves.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::ir::models::{
    ConversionMetric, Metric, MetricDefinition, SemanticModel, SemanticProject, StageModifiers,
};
use crate::ir::types::{Aggregation, ConversionCalculation, Grain, QueryFilters, TimeShift};
use crate::planner::_helpers::rows::home_time;
use crate::planner::_helpers::shape::reads_any;
use crate::planner::_helpers::sources::single_key;
use crate::planner::models::{BaseInput, ConversionRead, Inherited, MetricNode};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The metrics the query metric `reference` reads, as a tree over aggregate metrics with the query's `filters`, the first `view_filters` of them its view's.
pub(crate) fn query_metric<'project>(
    project: &'project SemanticProject,
    reference: &str,
    (filters, view_filters): (&[String], usize),
) -> Result<MetricNode<'project>, Diagnostic> {
    let metric: &Metric = resolve_metric(project, reference, None).ok_or_else(|| {
        Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("the query names metric \"{reference}\", which is not defined"),
            None,
        )
    })?;
    let inherited: Inherited = Inherited {
        filters: filters.to_vec(),
        query_filters: filters.len(),
        view_filters,
        ..Inherited::default()
    };
    metric_node(project, metric, (inherited, project.metrics.len()))
}

/// The tree `metric` reads, its filters and modifiers added to `inherited`, at most `depth` metrics deep.
fn metric_node<'project>(
    project: &'project SemanticProject,
    metric: &'project Metric,
    (inherited, depth): (Inherited, usize),
) -> Result<MetricNode<'project>, Diagnostic> {
    if depth == 0 {
        return Err(Diagnostic::error(
            DiagnosticCode::MetricCycle,
            format!("metric \"{}\" reads itself", metric.name),
            Some(&metric.origin),
        ));
    }
    let stage: &StageModifiers = &metric.stage;
    let mut inherited: Inherited = kept_query_filters(project, metric, inherited);
    if let Some(grain) = &stage.grain {
        let shifted: bool = inherited.time_shift.is_some() || inherited.fill.is_some();
        if inherited.grain.is_some()
            || shifted
            || stage.time_shift.is_some()
            || stage.fill.is_some()
        {
            return Err(not_yet(
                metric,
                "a grain modifier together with another grain modifier, time shift or fill",
            ));
        }
        if let Grain::Include { agg, .. } = grain
            && matches!(
                agg,
                Aggregation::Median
                    | Aggregation::Percentile { .. }
                    | Aggregation::SumBoolean
                    | Aggregation::CountDistinct
            )
        {
            return Err(not_yet(
                metric,
                "a grain that aggregates back with a median, percentile, sum_boolean or count_distinct",
            ));
        }
        inherited.grain = Some(grain.clone());
    }
    let outer_shift: bool = inherited.time_shift.is_some();
    if let Some(time_shift) = stage.time_shift {
        if inherited.time_shift.is_some() || inherited.fill.is_some() || inherited.grain.is_some() {
            return Err(not_yet(
                metric,
                "a time shift of a time-shifted, filled or regrouped metric",
            ));
        }
        inherited.time_shift = Some(time_shift);
        inherited.period_agg = stage.period_agg;
    }
    if let Some(fill) = &stage.fill {
        let own_offset: bool = matches!(
            stage.time_shift,
            Some(TimeShift::Offset { .. } | TimeShift::StartOf(_))
        );
        if outer_shift || own_offset || inherited.fill.is_some() || inherited.grain.is_some() {
            return Err(not_yet(
                metric,
                "a fill of a time-shifted, filled or regrouped metric",
            ));
        }
        inherited.fill = Some(fill.clone());
    }
    inherited.filters.extend(metric.filters.iter().cloned());
    if stage.time_shift.is_some() || stage.fill.is_some() {
        inherited.shifted_filters = inherited.filters.len();
    }
    match &metric.definition {
        MetricDefinition::Aggregate(aggregate) => {
            let model: &SemanticModel = metric
                .model
                .as_deref()
                .and_then(|name| model_named(project, name))
                .ok_or_else(|| {
                    Diagnostic::error(
                        DiagnosticCode::UnknownReference,
                        format!("metric \"{}\" belongs to no semantic model", metric.name),
                        Some(&metric.origin),
                    )
                })?;
            Ok(MetricNode::Base(BaseInput {
                metric: format!("{}.{}", model.name, metric.name),
                aggregate,
                model,
                filters: inherited.filters,
                query_filters: inherited.query_filters,
                shifted_filters: inherited.shifted_filters,
                view_filters: inherited.view_filters,
                time_shift: inherited.time_shift,
                fill: inherited.fill,
                period_agg: inherited.period_agg,
                grain: inherited.grain,
                origin: &metric.origin,
                conversion: None,
            }))
        }
        MetricDefinition::Stage { metric: input } => {
            let read: &Metric = read_metric(project, metric, input)?;
            metric_node(project, read, (inherited, depth - 1))
        }
        MetricDefinition::Conversion(conversion) => {
            conversion_node(project, (metric, conversion), (inherited, depth))
        }
        MetricDefinition::Expression { expr } => {
            let references = expression_references(expr).map_err(|error| {
                Diagnostic::error(
                    DiagnosticCode::InvalidExpression,
                    format!(
                        "metric \"{}\" has expression \"{expr}\", which is not valid SQL: {error}",
                        metric.name
                    ),
                    Some(&metric.origin),
                )
            })?;
            let mut inputs: Vec<(String, MetricNode<'project>)> = Vec::new();
            for reference in references {
                let dotted: String = reference.dotted();
                let read: &Metric = read_metric(project, metric, &dotted)?;
                let node: MetricNode<'project> =
                    metric_node(project, read, (inherited.clone(), depth - 1))?;
                inputs.push((dotted, node));
            }
            Ok(MetricNode::Expression {
                expr: expr.clone(),
                inputs,
            })
        }
    }
}

/// A conversion metric's tree: its conversions, each on the base row it follows, and for a rate their share of its base metric.
fn conversion_node<'project>(
    project: &'project SemanticProject,
    (metric, conversion): (&'project Metric, &'project ConversionMetric),
    (inherited, depth): (Inherited, usize),
) -> Result<MetricNode<'project>, Diagnostic> {
    if inherited.view_filters > 0 {
        return Err(not_yet(
            metric,
            "a conversion inside a semantic view with default filters or rls rules",
        ));
    }
    let filters: usize = inherited.filters.len();
    let mut sides: Vec<BaseInput<'project>> = Vec::new();
    for reference in [&conversion.base, &conversion.conversion] {
        let read: &Metric = read_metric(project, metric, reference)?;
        match metric_node(project, read, (inherited.clone(), depth - 1))? {
            MetricNode::Base(input)
                if input.filters.len() == filters
                    && input.time_shift.is_none()
                    && input.fill.is_none()
                    && input.grain.is_none()
                    && input.aggregate.non_additive.is_none()
                    && input.conversion.is_none() =>
            {
                sides.push(input);
            }
            _ => {
                return Err(not_yet(
                    metric,
                    "a conversion of a metric that is not an unfiltered aggregate",
                ));
            }
        }
    }
    let (Some(converted), Some(base)) = (sides.pop(), sides.pop()) else {
        return Err(not_yet(metric, "a conversion without two sides"));
    };
    let invalid = |message: String| {
        Diagnostic::error(
            DiagnosticCode::InvalidMetric,
            format!("metric \"{}\": {message}", metric.name),
            Some(&metric.origin),
        )
    };
    let (Some((_, base_grain)), Some((time, converted_grain))) =
        (home_time(&base)?, home_time(&converted)?)
    else {
        return Err(invalid(
            "a conversion needs a time dimension on both its base and conversion metrics"
                .to_owned(),
        ));
    };
    single_key(base.model, &conversion.entity).map_err(invalid)?;
    single_key(converted.model, &conversion.entity).map_err(invalid)?;
    let conversions: BaseInput<'project> = BaseInput {
        metric: converted.metric,
        conversion: Some(ConversionRead {
            metric: conversion,
            aggregate: converted.aggregate,
            model: converted.model,
            time,
            grain: base_grain.max(converted_grain),
        }),
        ..base.clone()
    };
    Ok(match conversion.calculation {
        ConversionCalculation::Count => MetricNode::Base(conversions),
        ConversionCalculation::Rate => MetricNode::Expression {
            expr: "CAST(conversions AS DOUBLE) / CAST(NULLIF(base, 0) AS DOUBLE)".to_owned(),
            inputs: vec![
                ("conversions".to_owned(), MetricNode::Base(conversions)),
                ("base".to_owned(), MetricNode::Base(base)),
            ],
        },
    })
}

/// The metric `reference` that `metric` reads, looked up among its model's metrics first.
fn read_metric<'project>(
    project: &'project SemanticProject,
    metric: &Metric,
    reference: &str,
) -> Result<&'project Metric, Diagnostic> {
    resolve_metric(project, reference, metric.model.as_deref()).ok_or_else(|| {
        Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!(
                "metric \"{}\" reads metric \"{reference}\", which is not defined",
                metric.name
            ),
            Some(&metric.origin),
        )
    })
}

/// `inherited` with only the query filters `kept` lets through: all of them, those reading none of the dropped dimensions, or none; its view's filters always stay.
fn kept_query_filters(
    project: &SemanticProject,
    metric: &Metric,
    inherited: Inherited,
) -> Inherited {
    let models: Vec<String> = metric_models(project, metric);
    let home: Vec<&str> = models.iter().map(String::as_str).collect();
    let dropped = |filter: &String| match &metric.stage.query_filters {
        QueryFilters::Keep => false,
        QueryFilters::Replace => true,
        QueryFilters::Drop(names) => expression_references(filter).is_ok_and(|references| {
            references
                .iter()
                .any(|reference| reads_any(project, &home, (&reference.dotted(), names)))
        }),
    };
    let (query, own) = inherited.filters.split_at(inherited.query_filters);
    let (view, asked) = query.split_at(inherited.view_filters);
    let query: Vec<String> = view
        .iter()
        .chain(asked.iter().filter(|filter| !dropped(filter)))
        .cloned()
        .collect();
    let dropped_count: usize = inherited.query_filters - query.len();
    Inherited {
        shifted_filters: inherited.shifted_filters.saturating_sub(dropped_count),
        query_filters: query.len(),
        filters: query.into_iter().chain(own.iter().cloned()).collect(),
        ..inherited
    }
}

/// The error for a metric whose definition the planner cannot write SQL for yet.
fn not_yet(metric: &Metric, what: &str) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::Unsupported,
        format!(
            "metric \"{}\" is {what}, which the query planner does not support yet",
            metric.name
        ),
        Some(&metric.origin),
    )
}

/// The semantic model named `name`.
pub(crate) fn model_named<'project>(
    project: &'project SemanticProject,
    name: &str,
) -> Option<&'project SemanticModel> {
    project
        .semantic_models
        .iter()
        .find(|model| model.name == name)
}
