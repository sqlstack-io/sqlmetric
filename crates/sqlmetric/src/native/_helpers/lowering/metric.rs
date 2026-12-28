//! Lowering one native metric.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::parse_aggregation::parse_aggregation;
use crate::ir::main::parse_conversion_window::parse_conversion_window;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::main::parse_time_shift::parse_time_shift;
use crate::ir::models::{
    AggregateMetric, AggregationWord, ConstantProperty, ConversionMetric, ConversionWindow, Metric,
    MetricDefinition, NonAdditiveDimension, StageModifiers, WindowChoice,
};
use crate::ir::types::{
    Aggregation, ConversionCalculation, Grain, Granularity, PeriodAgg, QueryFilters, TimeShift,
};
use crate::native::constants::PERCENTILE_AGG;
use crate::native::models::{
    ConversionEntry, FilterEntry, GrainEntry, MetricEntry, MetricSite, NonAdditiveEntry,
};

/// The metric `entry` defines at `site`, or every reason it cannot be read.
pub(crate) fn lower_metric(
    site: MetricSite,
    entry: MetricEntry,
) -> Result<Metric, Vec<Diagnostic>> {
    let definition: Result<MetricDefinition, String> = lower_definition(&site, &entry);
    let is_aggregate: bool = matches!(definition, Ok(MetricDefinition::Aggregate(_)));
    let filters: Result<(QueryFilters, Vec<String>), String> =
        lower_filter(entry.filter, is_aggregate);
    let grain: Result<Option<Grain>, String> = entry.grain.map(lower_grain).transpose();
    let time_shift: Result<Option<TimeShift>, String> = entry
        .time_shift
        .as_deref()
        .map(parse_time_shift)
        .transpose();
    let time_granularity: Result<Option<Granularity>, String> = entry
        .time_granularity
        .as_deref()
        .map(|word| {
            parse_granularity(word).ok_or_else(|| format!("unknown time_granularity \"{word}\""))
        })
        .transpose();
    let (definition, (query_filters, filters), (grain, time_shift), time_granularity) =
        match (definition, filters, (grain, time_shift), time_granularity) {
            (Ok(definition), Ok(filters), (Ok(grain), Ok(time_shift)), Ok(time_granularity)) => {
                (definition, filters, (grain, time_shift), time_granularity)
            }
            (definition, filters, (grain, time_shift), time_granularity) => {
                let problems: Vec<String> = [
                    definition.err(),
                    filters.err(),
                    grain.err(),
                    time_shift.err(),
                    time_granularity.err(),
                ]
                .into_iter()
                .flatten()
                .collect();
                return Err(diagnostics_at(&site, problems));
            }
        };
    if is_aggregate && (grain.is_some() || time_shift.is_some()) {
        let problem: String = "a base metric (agg = ...) cannot change grain or time; define a \
             stage metric with metric = \"<this metric>\" and the modifier instead"
            .to_owned();
        return Err(diagnostics_at(&site, vec![problem]));
    }
    Ok(Metric {
        name: site.name,
        model: site.model,
        label: entry.label,
        description: entry.description,
        definition,
        filters,
        stage: StageModifiers {
            grain,
            query_filters,
            time_shift,
            fill: None,
            period_agg: PeriodAgg::First,
        },
        hidden: entry.hidden,
        time_granularity,
        origin: site.origin,
    })
}

fn diagnostics_at(site: &MetricSite, problems: Vec<String>) -> Vec<Diagnostic> {
    problems
        .into_iter()
        .map(|problem| {
            Diagnostic::error(
                DiagnosticCode::InvalidMetric,
                format!("metric \"{}\": {problem}", site.name),
                Some(&site.origin),
            )
        })
        .collect()
}

fn lower_definition(site: &MetricSite, entry: &MetricEntry) -> Result<MetricDefinition, String> {
    let aggregate_only: bool = entry.time_dimension.is_some() || entry.non_additive.is_some();
    if let Some(conversion) = &entry.conversion {
        if entry.agg.is_some() || entry.metric.is_some() || entry.expr.is_some() || aggregate_only {
            return Err(
                "a conversion metric takes no agg, metric, expr, time_dimension or non_additive"
                    .to_owned(),
            );
        }
        return lower_conversion(conversion).map(MetricDefinition::Conversion);
    }
    let definition: MetricDefinition = match (&entry.agg, &entry.metric, &entry.expr) {
        (Some(agg), None, expr) => {
            return lower_aggregate(site, entry, agg, expr.as_deref())
                .map(MetricDefinition::Aggregate);
        }
        (None, Some(metric), None) => MetricDefinition::Stage {
            metric: metric.clone(),
        },
        (None, None, Some(expr)) => MetricDefinition::Expression { expr: expr.clone() },
        (None, Some(_), Some(_)) => {
            return Err("give either metric = ... or expr = ..., not both".to_owned());
        }
        (Some(_), Some(_), _) => {
            return Err("give either agg = ... or metric = ..., not both".to_owned());
        }
        (None, None, None) => return Err("needs agg = ..., metric = ... or expr = ...".to_owned()),
    };
    if aggregate_only {
        return Err("time_dimension and non_additive need agg = ...".to_owned());
    }
    Ok(definition)
}

fn lower_conversion(entry: &ConversionEntry) -> Result<ConversionMetric, String> {
    let window: Option<ConversionWindow> = entry
        .window
        .as_deref()
        .map(parse_conversion_window)
        .transpose()?;
    let calculation: ConversionCalculation = match entry.calculation.as_deref() {
        None | Some("rate") => ConversionCalculation::Rate,
        Some("count") => ConversionCalculation::Count,
        Some(other) => {
            return Err(format!(
                "unknown conversion calculation \"{other}\"; expected rate or count"
            ));
        }
    };
    Ok(ConversionMetric {
        base: entry.base.clone(),
        conversion: entry.converted.clone(),
        entity: entry.entity.clone(),
        window,
        calculation,
        constant_properties: entry
            .constant_properties
            .iter()
            .map(|property| ConstantProperty {
                base: property.base.clone(),
                conversion: property.converted.clone(),
            })
            .collect(),
    })
}

fn lower_aggregate(
    site: &MetricSite,
    entry: &MetricEntry,
    agg: &str,
    expr: Option<&str>,
) -> Result<AggregateMetric, String> {
    if site.model.is_none() {
        return Err(
            "a base metric (agg = ...) belongs to a semantic model; define it in \
             [semantic_model.<name>.metrics]"
                .to_owned(),
        );
    }
    let percentile_options: bool =
        entry.percentile.is_some() || entry.discrete || entry.approximate;
    if percentile_options && agg != PERCENTILE_AGG {
        return Err("percentile, discrete and approximate need agg = \"percentile\"".to_owned());
    }
    let agg: Aggregation = parse_aggregation(&AggregationWord {
        agg,
        percentile: entry.percentile,
        discrete: entry.discrete,
        approximate: entry.approximate,
    })?;
    let non_additive: Option<NonAdditiveDimension> = entry
        .non_additive
        .as_ref()
        .map(lower_non_additive)
        .transpose()?;
    Ok(AggregateMetric {
        agg,
        expr: expr.unwrap_or(&site.name).to_owned(),
        time_dimension: entry.time_dimension.clone(),
        non_additive,
    })
}

fn lower_filter(
    entry: Option<FilterEntry>,
    is_aggregate: bool,
) -> Result<(QueryFilters, Vec<String>), String> {
    match entry {
        None => Ok((QueryFilters::Keep, Vec::new())),
        Some(FilterEntry::Rows(rows)) => Ok((QueryFilters::Keep, rows.into_vec())),
        Some(FilterEntry::Stage(_)) if is_aggregate => Err(
            "a base metric's filter is a row filter such as \"status = 'paid'\"; to drop or \
             replace query filters, define a stage metric with metric = \"<this metric>\""
                .to_owned(),
        ),
        Some(FilterEntry::Stage(stage)) => {
            let extend: Vec<String> = stage.extend.unwrap_or_default();
            match (stage.drop, stage.replace) {
                (Some(_), Some(_)) => Err("filter takes drop or replace, not both".to_owned()),
                (Some(drop), None) => Ok((QueryFilters::Drop(drop), extend)),
                (None, Some(replace)) => Ok((QueryFilters::Replace, [replace, extend].concat())),
                (None, None) => Ok((QueryFilters::Keep, extend)),
            }
        }
    }
}

fn lower_grain(entry: GrainEntry) -> Result<Grain, String> {
    match (entry.keep_only, entry.exclude, entry.include, entry.agg) {
        (Some(keep_only), None, None, None) => Ok(Grain::KeepOnly(keep_only)),
        (None, Some(exclude), None, None) => Ok(Grain::Exclude(exclude)),
        (None, None, Some(dimensions), Some(agg)) => Ok(Grain::Include {
            dimensions,
            agg: parse_aggregation(&AggregationWord {
                agg: &agg,
                percentile: None,
                discrete: false,
                approximate: false,
            })?,
        }),
        (None, None, Some(_), None) => Err(
            "grain include needs agg, how the finer values aggregate back, such as \
             grain = { include = [\"metric_time__day\"], agg = \"average\" }"
                .to_owned(),
        ),
        (_, _, None, Some(_)) => Err("grain agg only goes with include".to_owned()),
        _ => Err("grain takes exactly one of keep_only, exclude or include".to_owned()),
    }
}

fn lower_non_additive(entry: &NonAdditiveEntry) -> Result<NonAdditiveDimension, String> {
    let keep: WindowChoice = match entry.keep.as_deref() {
        None | Some("min") => WindowChoice::Min,
        Some("max") => WindowChoice::Max,
        Some(other) => {
            return Err(format!(
                "non_additive keep \"{other}\" is unknown; expected min or max"
            ));
        }
    };
    Ok(NonAdditiveDimension {
        dimension: entry.dimension.clone(),
        keep,
        window_groupings: entry.window_groupings.clone(),
    })
}
