//! Metric checks: inputs, expressions, filters, modifiers, cycles and the time spine.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::{
    AggregateMetric, Metric, MetricDefinition, SemanticModel, SemanticProject,
};
use crate::ir::types::{Grain, Granularity, QueryFilters};
use crate::resolve::main::metric_inputs::metric_inputs;
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::validation::_helpers::columns::column_diagnostics;
use crate::validation::_helpers::reachability::{dimension_diagnostics, filter_diagnostics};
use crate::validation::_helpers::timing::untimed_metrics;
use crate::validation::models::ReadSite;

/// Every metric's broken inputs, filters, modifiers and cycles.
pub(crate) fn metric_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    project
        .metrics
        .iter()
        .flat_map(|metric| one_metric_diagnostics(project, metric))
        .collect()
}

fn one_metric_diagnostics(project: &SemanticProject, metric: &Metric) -> Vec<Diagnostic> {
    let what: String = format!("metric \"{}\"", display_name(metric));
    let model: Option<&SemanticModel> = metric.model.as_deref().and_then(|name| {
        project
            .semantic_models
            .iter()
            .find(|model| model.name == name)
    });
    if let (Some(name), None) = (&metric.model, model) {
        return vec![Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("{what} belongs to model \"{name}\", which does not exist"),
            Some(&metric.origin),
        )];
    }
    let home: Vec<String> = metric_models(project, metric);
    let untimed: Vec<String> = untimed_metrics(project, &[metric]);
    let site: ReadSite<'_> = ReadSite {
        what: &what,
        home: &home,
        untimed: &untimed,
        origin: &metric.origin,
    };
    let mut diagnostics: Vec<Diagnostic> = match (&metric.definition, model) {
        (MetricDefinition::Aggregate(aggregate), Some(model)) => {
            aggregate_diagnostics(model, aggregate, site)
        }
        _ => input_diagnostics(project, metric, site),
    };
    let columns_of: Option<&SemanticModel> =
        model.filter(|_| matches!(metric.definition, MetricDefinition::Aggregate(_)));
    let filter_what: String = format!("{what} filter");
    for filter in &metric.filters {
        let filter_site: ReadSite<'_> = ReadSite {
            what: &filter_what,
            ..site
        };
        diagnostics.extend(filter_diagnostics(project, filter, columns_of, filter_site));
    }
    diagnostics.extend(stage_diagnostics(project, metric, site));
    diagnostics.extend(conversion_diagnostics(project, metric, site));
    diagnostics.extend(cycle_diagnostics(project, metric, &what));
    diagnostics.extend(default_grain_diagnostics(project, metric, site));
    diagnostics
}

/// A metric's `time_granularity` finer than the coarsest grain of the time dimensions its aggregate inputs read, which MetricFlow's `MetricTimeGranularityRule` refuses: `metric_time` cannot be read finer than its data.
fn default_grain_diagnostics(
    project: &SemanticProject,
    metric: &Metric,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let Some(own) = metric.time_granularity else {
        return Vec::new();
    };
    match coarsest_input_grain(project, metric, &[]) {
        Some(coarsest) if own < coarsest => vec![Diagnostic::error(
            DiagnosticCode::InvalidMetric,
            format!(
                "{}: time_granularity \"{}\" is finer than \"{}\", the grain of the time it aggregates over",
                site.what,
                granularity_name(own),
                granularity_name(coarsest)
            ),
            Some(site.origin),
        )],
        _ => Vec::new(),
    }
}

/// The coarsest grain among the time dimensions `metric`'s aggregate inputs read, `path` holding the metrics read on the way to it, so a cycle reads nothing.
fn coarsest_input_grain(
    project: &SemanticProject,
    metric: &Metric,
    path: &[&Metric],
) -> Option<Granularity> {
    if path.iter().any(|read| std::ptr::eq(*read, metric)) {
        return None;
    }
    match &metric.definition {
        MetricDefinition::Aggregate(aggregate) => {
            let model: &SemanticModel = project
                .semantic_models
                .iter()
                .find(|model| Some(&model.name) == metric.model.as_ref())?;
            let name: &String = aggregate
                .time_dimension
                .as_ref()
                .or(model.default_time_dimension.as_ref())?;
            model
                .dimensions
                .iter()
                .find(|dimension| dimension.name == *name)
                .and_then(|dimension| dimension.time_granularity)
        }
        _ => {
            let below: Vec<&Metric> = [path, &[metric]].concat();
            let inputs: Vec<&Metric> = metric_inputs(metric)
                .unwrap_or_default()
                .iter()
                .filter_map(|reference| resolve_metric(project, reference, metric.model.as_deref()))
                .collect();
            inputs
                .into_iter()
                .filter_map(|input| coarsest_input_grain(project, input, &below))
                .max()
        }
    }
}

fn display_name(metric: &Metric) -> String {
    match &metric.model {
        Some(model) => format!("{model}.{}", metric.name),
        None => metric.name.clone(),
    }
}

fn aggregate_diagnostics(
    model: &SemanticModel,
    aggregate: &AggregateMetric,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let expression_what: String = format!("{} expression", site.what);
    let mut diagnostics: Vec<Diagnostic> =
        column_diagnostics(model, &aggregate.expr, (&expression_what, site.origin));
    let mut time_dimensions: Vec<&String> = aggregate.time_dimension.iter().collect();
    if let Some(non_additive) = &aggregate.non_additive {
        time_dimensions.push(&non_additive.dimension);
        for grouping in &non_additive.window_groupings {
            if !model.entities.iter().any(|entity| entity.name == *grouping) {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::UnknownReference,
                    format!(
                        "{}: window grouping \"{grouping}\" is not an entity of model \"{}\"",
                        site.what, model.name
                    ),
                    Some(site.origin),
                ));
            }
        }
    }
    for name in time_dimensions {
        let is_time: bool = model
            .dimensions
            .iter()
            .any(|dimension| dimension.name == *name && dimension.time_granularity.is_some());
        if !is_time {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidTime,
                format!(
                    "{}: \"{name}\" is not a time dimension of model \"{}\"",
                    site.what, model.name
                ),
                Some(site.origin),
            ));
        }
    }
    diagnostics
}

fn input_diagnostics(
    project: &SemanticProject,
    metric: &Metric,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let inputs: Vec<String> = match metric_inputs(metric) {
        Ok(inputs) => inputs,
        Err(error) => {
            return vec![Diagnostic::error(
                DiagnosticCode::InvalidExpression,
                format!("{} expression is not valid SQL: {error}", site.what),
                Some(site.origin),
            )];
        }
    };
    let scope: String = match &metric.model {
        Some(model) => format!("model \"{model}\"'s metrics or the project metrics"),
        None => "the project metrics; qualify a model's metric as <model>.<metric>".to_owned(),
    };
    inputs
        .iter()
        .filter(|input| resolve_metric(project, input, metric.model.as_deref()).is_none())
        .map(|input| {
            Diagnostic::error(
                DiagnosticCode::UnknownReference,
                format!(
                    "{} reads \"{input}\", which is not among {scope}",
                    site.what
                ),
                Some(site.origin),
            )
        })
        .collect()
}

fn stage_diagnostics(
    project: &SemanticProject,
    metric: &Metric,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let grain: &[String] = match &metric.stage.grain {
        Some(Grain::KeepOnly(names) | Grain::Exclude(names)) => names,
        Some(Grain::Include { dimensions, .. }) => dimensions,
        None => &[],
    };
    let dropped: &[String] = match &metric.stage.query_filters {
        QueryFilters::Drop(names) => names,
        QueryFilters::Keep | QueryFilters::Replace => &[],
    };
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for (kind, names) in [("grain", grain), ("dropped filter", dropped)] {
        let what: String = format!("{} {kind}", site.what);
        for name in names {
            diagnostics.extend(dimension_diagnostics(
                project,
                name,
                ReadSite {
                    what: &what,
                    ..site
                },
            ));
        }
    }
    if metric.stage.time_shift.is_some() {
        diagnostics.extend(time_shift_diagnostics(project, site));
    }
    diagnostics
}

/// An error for each side of a conversion without a time, and each model it reads that lacks the entity it converts by or a constant property's dimension.
fn conversion_diagnostics(
    project: &SemanticProject,
    metric: &Metric,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let MetricDefinition::Conversion(conversion) = &metric.definition else {
        return Vec::new();
    };
    let base_properties: Vec<&str> = conversion
        .constant_properties
        .iter()
        .map(|property| property.base.as_str())
        .collect();
    let converted_properties: Vec<&str> = conversion
        .constant_properties
        .iter()
        .map(|property| property.conversion.as_str())
        .collect();
    let mut problems: Vec<(DiagnosticCode, String)> = Vec::new();
    for (side, reference, properties) in [
        ("base", &conversion.base, base_properties),
        ("conversion", &conversion.conversion, converted_properties),
    ] {
        let Some(read) = resolve_metric(project, reference, metric.model.as_deref()) else {
            continue;
        };
        for untimed in untimed_metrics(project, &[read]) {
            problems.push((
                DiagnosticCode::InvalidTime,
                format!(
                    "its {side} metric \"{untimed}\" has no time_dimension and its model no \
                     default_time_dimension, which a conversion compares"
                ),
            ));
        }
        for model in metric_models(project, read) {
            if !model_has(project, &model, (&conversion.entity, false)) {
                problems.push((
                    DiagnosticCode::UnknownReference,
                    format!(
                        "converts by entity \"{}\", which model \"{model}\" does not have",
                        conversion.entity
                    ),
                ));
            }
            for property in properties
                .iter()
                .filter(|name| !model_has(project, &model, (name, true)))
            {
                problems.push((
                    DiagnosticCode::UnknownReference,
                    format!("keeps constant property \"{property}\", which model \"{model}\" has no dimension or entity for"),
                ));
            }
        }
    }
    problems
        .into_iter()
        .map(|(code, problem)| {
            Diagnostic::error(code, format!("{} {problem}", site.what), Some(site.origin))
        })
        .collect()
}

/// Whether the semantic model `model` has the entity `name`, or with `or_dimension` a dimension of that name.
fn model_has(project: &SemanticProject, model: &str, (name, or_dimension): (&str, bool)) -> bool {
    let Some(found) = project
        .semantic_models
        .iter()
        .find(|candidate| candidate.name == model)
    else {
        return false;
    };
    let entity: bool = found
        .entities
        .iter()
        .any(|candidate| candidate.name == name);
    let dimension: bool = found
        .dimensions
        .iter()
        .any(|candidate| candidate.name == name);
    entity || (or_dimension && dimension)
}

fn time_shift_diagnostics(project: &SemanticProject, site: ReadSite<'_>) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if project.time_spine.is_none() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::MissingTimeSpine,
            format!(
                "{} shifts time, which needs the project's time spine: set [semantic] time_spine in sqlmetric.toml",
                site.what
            ),
            Some(site.origin),
        ));
    }
    for untimed in site.untimed {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::InvalidTime,
            format!(
                "{} shifts time, but metric \"{untimed}\" has no time_dimension and its model no \
                 default_time_dimension",
                site.what
            ),
            Some(site.origin),
        ));
    }
    diagnostics
}

/// A diagnostic when following `metric`'s inputs leads back to it.
fn cycle_diagnostics(project: &SemanticProject, metric: &Metric, what: &str) -> Vec<Diagnostic> {
    let mut pending: Vec<(&Metric, Vec<String>)> = vec![(metric, vec![display_name(metric)])];
    let mut visited: Vec<String> = Vec::new();
    while let Some((current, path)) = pending.pop() {
        for input in metric_inputs(current).unwrap_or_default() {
            let Some(next) = resolve_metric(project, &input, current.model.as_deref()) else {
                continue;
            };
            let name: String = display_name(next);
            let longer: Vec<String> = [path.clone(), vec![name.clone()]].concat();
            if std::ptr::eq(next, metric) {
                return vec![Diagnostic::error(
                    DiagnosticCode::MetricCycle,
                    format!("{what} depends on itself: {}", longer.join(" -> ")),
                    Some(&metric.origin),
                )];
            }
            if !visited.contains(&name) {
                visited.push(name);
                pending.push((next, longer));
            }
        }
    }
    Vec::new()
}
