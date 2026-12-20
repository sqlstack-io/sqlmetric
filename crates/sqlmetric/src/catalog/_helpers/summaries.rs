//! One-line descriptions of metrics, entities and dimensions.

use crate::catalog::models::MetricSummary;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::{Dimension, Entity, Metric, MetricDefinition};
use crate::ir::types::{
    Aggregation, ConversionCalculation, EntityKind, Grain, QueryFilters, TimeShift,
};

/// `metric` in short, named as queries name it.
pub(crate) fn metric_summary(metric: &Metric) -> MetricSummary {
    MetricSummary {
        name: match &metric.model {
            Some(model) => format!("{model}.{}", metric.name),
            None => metric.name.clone(),
        },
        summary: metric_definition_text(metric),
        description: metric.description.clone(),
    }
}

/// How `metric` is computed, such as `sum(net_amount) where status = 'paid'`.
pub(crate) fn metric_definition_text(metric: &Metric) -> String {
    let mut parts: Vec<String> = vec![match &metric.definition {
        MetricDefinition::Aggregate(aggregate) => {
            format!("{}({})", aggregation_name(aggregate.agg), aggregate.expr)
        }
        MetricDefinition::Expression { expr } => expr.clone(),
        MetricDefinition::Stage { metric } => metric.clone(),
        MetricDefinition::Conversion(conversion) => {
            let window: String = conversion.window.map_or_else(String::new, |window| {
                let plural: &str = if window.periods == 1 { "" } else { "s" };
                format!(
                    " within {} {}{plural}",
                    window.periods,
                    granularity_name(window.unit)
                )
            });
            let what: &str = match conversion.calculation {
                ConversionCalculation::Rate => "conversion rate",
                ConversionCalculation::Count => "conversions",
            };
            format!(
                "{what} from {} to {} by {}{window}",
                conversion.base, conversion.conversion, conversion.entity
            )
        }
    }];
    if !metric.filters.is_empty() {
        parts.push(format!("where {}", metric.filters.join(" and ")));
    }
    match &metric.stage.grain {
        Some(Grain::KeepOnly(names)) => parts.push(format!("grain keep_only {}", names.join(", "))),
        Some(Grain::Exclude(names)) => parts.push(format!("grain exclude {}", names.join(", "))),
        Some(Grain::Include { dimensions, agg }) => parts.push(format!(
            "grain include {}, then {}",
            dimensions.join(", "),
            aggregation_name(*agg)
        )),
        None => {}
    }
    match &metric.stage.query_filters {
        QueryFilters::Keep => {}
        QueryFilters::Drop(names) => {
            parts.push(format!("ignoring filters on {}", names.join(", ")))
        }
        QueryFilters::Replace => parts.push("ignoring query filters".to_owned()),
    }
    if let Some(shift) = metric.stage.time_shift {
        parts.push(time_shift_text(shift));
    }
    parts.join(", ")
}

/// `primary`, `foreign` and so on, with a role's referenced model.
pub(crate) fn entity_text(entity: &Entity) -> String {
    let kind: &str = match entity.kind {
        EntityKind::Primary => "primary",
        EntityKind::Unique => "unique",
        EntityKind::Foreign => "foreign",
        EntityKind::Natural => "natural",
    };
    match &entity.references {
        Some(model) => format!("{} ({kind}, references {model})", entity.name),
        None => format!("{} ({kind})", entity.name),
    }
}

/// `categorical`, or `time, day`.
pub(crate) fn dimension_kind(dimension: &Dimension) -> String {
    match dimension.time_granularity {
        Some(granularity) => format!("time, {}", granularity_name(granularity)),
        None => "categorical".to_owned(),
    }
}

fn aggregation_name(agg: Aggregation) -> String {
    match agg {
        Aggregation::Sum => "sum".to_owned(),
        Aggregation::SumBoolean => "sum_boolean".to_owned(),
        Aggregation::Count => "count".to_owned(),
        Aggregation::CountDistinct => "count_distinct".to_owned(),
        Aggregation::Min => "min".to_owned(),
        Aggregation::Max => "max".to_owned(),
        Aggregation::Average => "average".to_owned(),
        Aggregation::Median => "median".to_owned(),
        Aggregation::Percentile { percentile, .. } => format!("percentile {percentile}"),
    }
}

fn time_shift_text(shift: TimeShift) -> String {
    match shift {
        TimeShift::Offset { periods, unit } => format!("{periods:+} {}", granularity_name(unit)),
        TimeShift::ToDate(unit) => format!("{} to date", granularity_name(unit)),
        TimeShift::Rolling { periods, unit } => {
            format!("rolling {periods} {}", granularity_name(unit))
        }
        TimeShift::Cumulative => "cumulative".to_owned(),
        TimeShift::StartOf(unit) => format!("start of {}", granularity_name(unit)),
    }
}
