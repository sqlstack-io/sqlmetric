//! A MetricFlow metric as IR metrics: the metric itself, and hidden stages for filtered, renamed or shifted inputs.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::rename_references::rename_references;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{
    ConstantProperty, ConversionMetric, ConversionWindow, Metric, MetricDefinition, Origin,
    StageModifiers, TimeSpineFill,
};
use crate::ir::types::{ConversionCalculation, Granularity, PeriodAgg, TimeShift};
use crate::metricflow::_helpers::lowering::model::aggregate_metric;
use crate::metricflow::_helpers::lowering::templates::translate_filter;
use crate::metricflow::constants::DEFAULT_PERIOD_AGG;
use crate::metricflow::models::{
    LoweredMetric, MfConversionParams, MfMeasureInput, MfMetric, MfMetricInput, MfWhereFilters,
    MfWindow,
};

/// `metric` as a project metric reading measures as `model.measure`, with the hidden metrics it needs; a `time_granularity` among the time spine's `custom_grains` leaves it out.
pub(crate) fn lower_mf_metric(
    metric: &MfMetric,
    (measures, custom_grains): (&[(String, String)], &[String]),
    manifest: &str,
) -> LoweredMetric {
    let origin: Origin = Origin {
        file: metric
            .metadata
            .as_ref()
            .and_then(|metadata| metadata.repo_file_path.clone())
            .unwrap_or_else(|| manifest.to_owned()),
        item: format!("metric.{}", metric.name),
    };
    let time_granularity: Result<Option<Granularity>, (DiagnosticCode, String)> = metric
        .time_granularity
        .as_deref()
        .map(|word| match parse_granularity(word) {
            Some(standard) => Ok(standard),
            None if custom_grains.contains(&word.to_owned()) => granularity(word),
            None => Err((
                DiagnosticCode::InvalidMetric,
                format!("has unknown time_granularity \"{word}\""),
            )),
        })
        .transpose();
    let result: Lowering = match metric.kind.as_str() {
        "simple" => simple(metric, measures, &origin),
        "cumulative" => cumulative(metric, measures, &origin),
        "ratio" => ratio(metric, &origin).map(|metrics| (metrics, Vec::new())),
        "derived" => derived(metric, &origin).map(|metrics| (metrics, Vec::new())),
        "conversion" => conversion(metric, measures, &origin).map(|metrics| (metrics, Vec::new())),
        other => Err((
            DiagnosticCode::Unsupported,
            format!("its type \"{other}\" is not a metric type sqlmetric knows"),
        )),
    };
    let result: Lowering = match (time_granularity, result) {
        (Ok(time_granularity), Ok((mut metrics, warnings))) => {
            if let Some(main) = metrics.first_mut() {
                main.time_granularity = time_granularity;
            }
            Ok((metrics, warnings))
        }
        (Err(failure), _) | (_, Err(failure)) => Err(failure),
    };
    let what: String = format!("metric \"{}\"", metric.name);
    let (metrics, warnings, failure) = match result {
        Ok((metrics, warnings)) => (metrics, warnings, None),
        Err(failure) => (Vec::new(), Vec::new(), Some(failure)),
    };
    let mut diagnostics: Vec<Diagnostic> = warnings
        .into_iter()
        .map(|warning| {
            Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!("{what} {warning}"),
                Some(&origin),
            )
        })
        .collect();
    let metrics: Vec<Metric> = match failure {
        None => {
            let mut metrics = metrics;
            if let Some(main) = metrics.first_mut() {
                main.label = metric.label.clone().filter(|label| *label != metric.name);
                main.description = metric
                    .description
                    .clone()
                    .filter(|description| !description.is_empty());
                main.hidden = metric.type_params.is_private == Some(true);
            }
            metrics
        }
        Some((DiagnosticCode::Unsupported, message)) => {
            diagnostics.push(Diagnostic::warning(
                DiagnosticCode::Unsupported,
                format!("{what} is left out: {message}"),
                Some(&origin),
            ));
            Vec::new()
        }
        Some((code, message)) => {
            diagnostics.push(Diagnostic::error(
                code,
                format!("{what} {message}"),
                Some(&origin),
            ));
            Vec::new()
        }
    };
    LoweredMetric {
        metrics,
        diagnostics,
    }
}

/// Lowered metrics with warnings about what they ignore, or the code and message of why they cannot be lowered.
type Lowering = Result<(Vec<Metric>, Vec<String>), (DiagnosticCode, String)>;

/// Lowered metrics, or the code and message of why they cannot be lowered.
type Metrics = Result<Vec<Metric>, (DiagnosticCode, String)>;

fn simple(metric: &MfMetric, measures: &[(String, String)], origin: &Origin) -> Lowering {
    let params = &metric.type_params;
    let mut filters: Vec<String> = filters(metric.filter.as_ref())?;
    if let Some(aggregation) = &params.metric_aggregation_params {
        let base: Metric = aggregate_metric(
            (&metric.name, &aggregation.semantic_model),
            (
                &aggregation.agg,
                aggregation.agg_params.as_ref(),
                params.expr.as_ref(),
            ),
            (
                aggregation.agg_time_dimension.as_ref(),
                aggregation.non_additive_dimension.as_ref(),
            ),
            origin,
        )
        .map_err(|message| (DiagnosticCode::InvalidMetric, message))?;
        let (fill, warnings) =
            time_spine_fill(params.join_to_timespine, params.fill_nulls_with.as_ref());
        let input: String = format!("{}.{}", aggregation.semantic_model, metric.name);
        let mut filled: Metric = stage((&metric.name, input), (filters, None), origin);
        filled.stage.fill = fill;
        return Ok((vec![filled, base], warnings));
    }
    let measure: &MfMeasureInput = params.measure.as_ref().ok_or_else(|| {
        (
            DiagnosticCode::InvalidMetric,
            "is simple but names no measure".to_owned(),
        )
    })?;
    filters.extend(self::filters(measure.filter.as_ref())?);
    let (fill, warnings) =
        time_spine_fill(measure.join_to_timespine, measure.fill_nulls_with.as_ref());
    let input: String = measure_reference(&measure.name, measures)?;
    let mut filled: Metric = stage((&metric.name, input), (filters, None), origin);
    filled.stage.fill = fill;
    Ok((vec![filled], warnings))
}

fn cumulative(metric: &MfMetric, measures: &[(String, String)], origin: &Origin) -> Lowering {
    let params = &metric.type_params;
    let cumulative = params.cumulative_type_params.as_ref();
    let mut filters: Vec<String> = filters(metric.filter.as_ref())?;
    let mut warnings: Vec<String> = Vec::new();
    let mut fill: Option<TimeSpineFill> = None;
    let input: String = match (
        cumulative.and_then(|cumulative| cumulative.metric.as_ref()),
        &params.measure,
    ) {
        (Some(input), _) => {
            filters.extend(self::filters(input.filter.as_ref())?);
            input.name.clone()
        }
        (None, Some(measure)) => {
            filters.extend(self::filters(measure.filter.as_ref())?);
            let (measure_fill, fill_warnings) =
                time_spine_fill(measure.join_to_timespine, measure.fill_nulls_with.as_ref());
            fill = measure_fill;
            warnings.extend(fill_warnings);
            measure_reference(&measure.name, measures)?
        }
        (None, None) => {
            return Err((
                DiagnosticCode::InvalidMetric,
                "is cumulative but names no metric or measure".to_owned(),
            ));
        }
    };
    let window: Option<&MfWindow> = cumulative
        .and_then(|cumulative| cumulative.window.as_ref())
        .or(params.window.as_ref());
    let grain_to_date: Option<&String> = cumulative
        .and_then(|cumulative| cumulative.grain_to_date.as_ref())
        .or(params.grain_to_date.as_ref());
    let time_shift: TimeShift = match (window, grain_to_date) {
        (Some(window), _) => {
            let (periods, unit) = window_periods(window)?;
            let periods: u32 = u32::try_from(periods).map_err(|_| {
                (
                    DiagnosticCode::InvalidMetric,
                    format!("has a window of {periods} periods"),
                )
            })?;
            TimeShift::Rolling { periods, unit }
        }
        (None, Some(grain)) => TimeShift::ToDate(granularity(grain)?),
        (None, None) => TimeShift::Cumulative,
    };
    let period_agg: PeriodAgg = match cumulative
        .and_then(|cumulative| cumulative.period_agg.as_deref())
        .unwrap_or(DEFAULT_PERIOD_AGG)
    {
        "first" => PeriodAgg::First,
        "last" => PeriodAgg::Last,
        "average" => PeriodAgg::Average,
        other => {
            return Err((
                DiagnosticCode::InvalidMetric,
                format!("has period_agg \"{other}\"; expected first, last or average"),
            ));
        }
    };
    let mut accumulated: Metric = stage((&metric.name, input), (filters, Some(time_shift)), origin);
    accumulated.stage.period_agg = period_agg;
    accumulated.stage.fill = fill;
    Ok((vec![accumulated], warnings))
}

fn ratio(metric: &MfMetric, origin: &Origin) -> Metrics {
    let params = &metric.type_params;
    let (Some(numerator), Some(denominator)) = (&params.numerator, &params.denominator) else {
        return Err((
            DiagnosticCode::InvalidMetric,
            "is a ratio without a numerator and a denominator".to_owned(),
        ));
    };
    let mut helpers: Vec<Metric> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    for (role, input) in [("numerator", numerator), ("denominator", denominator)] {
        let (name, helper) = metric_input(&metric.name, role, input, origin)?;
        names.push(name);
        helpers.extend(helper);
    }
    let [numerator, denominator] = names.as_slice() else {
        return Err((
            DiagnosticCode::InvalidMetric,
            "is a ratio without a numerator and a denominator".to_owned(),
        ));
    };
    let expression: Metric = Metric {
        definition: MetricDefinition::Expression {
            expr: format!("CAST({numerator} AS DOUBLE) / CAST(NULLIF({denominator}, 0) AS DOUBLE)"),
        },
        filters: filters(metric.filter.as_ref())?,
        ..stage((&metric.name, String::new()), (Vec::new(), None), origin)
    };
    Ok([vec![expression], helpers].concat())
}

fn derived(metric: &MfMetric, origin: &Origin) -> Metrics {
    let params = &metric.type_params;
    let expr: &String = params.expr.as_ref().ok_or_else(|| {
        (
            DiagnosticCode::InvalidMetric,
            "is derived but has no expr".to_owned(),
        )
    })?;
    let mut helpers: Vec<Metric> = Vec::new();
    let mut renames: Vec<(String, String)> = Vec::new();
    for input in params.metrics.iter().flatten() {
        let written: String = input.alias.clone().unwrap_or_else(|| input.name.clone());
        let (name, helper) = metric_input(&metric.name, &written, input, origin)?;
        helpers.extend(helper);
        renames.push((written, name));
    }
    let expr: String = rename_references(expr, &renames).map_err(|error| {
        (
            DiagnosticCode::InvalidExpression,
            format!("expr \"{expr}\" is not valid SQL: {error}"),
        )
    })?;
    let expression: Metric = Metric {
        definition: MetricDefinition::Expression { expr },
        filters: filters(metric.filter.as_ref())?,
        ..stage((&metric.name, String::new()), (Vec::new(), None), origin)
    };
    Ok([vec![expression], helpers].concat())
}

fn conversion(metric: &MfMetric, measures: &[(String, String)], origin: &Origin) -> Metrics {
    let params: &MfConversionParams = metric
        .type_params
        .conversion_type_params
        .as_ref()
        .ok_or_else(|| {
            (
                DiagnosticCode::InvalidMetric,
                "is a conversion without conversion_type_params".to_owned(),
            )
        })?;
    let base: String = conversion_input(
        "base",
        (params.base_measure.as_ref(), params.base_metric.as_ref()),
        measures,
    )?;
    let conversion: String = conversion_input(
        "conversion",
        (
            params.conversion_measure.as_ref(),
            params.conversion_metric.as_ref(),
        ),
        measures,
    )?;
    let window: Option<ConversionWindow> = match &params.window {
        Some(window) => {
            let (periods, unit) = window_periods(window)?;
            let periods: u32 = u32::try_from(periods).map_err(|_| {
                (
                    DiagnosticCode::InvalidMetric,
                    format!("has a window of {periods} periods"),
                )
            })?;
            Some(ConversionWindow { periods, unit })
        }
        None => None,
    };
    let calculation: ConversionCalculation = match params.calculation.as_deref() {
        None | Some("conversion_rate") => ConversionCalculation::Rate,
        Some("conversions") => ConversionCalculation::Count,
        Some(other) => {
            return Err((
                DiagnosticCode::InvalidMetric,
                format!("has calculation \"{other}\"; expected conversion_rate or conversions"),
            ));
        }
    };
    let constant_properties: Vec<ConstantProperty> = params
        .constant_properties
        .iter()
        .flatten()
        .map(|property| ConstantProperty {
            base: property.base_property.clone(),
            conversion: property.conversion_property.clone(),
        })
        .collect();
    Ok(vec![Metric {
        definition: MetricDefinition::Conversion(ConversionMetric {
            base,
            conversion,
            entity: params.entity.clone(),
            window,
            calculation,
            constant_properties,
        }),
        filters: filters(metric.filter.as_ref())?,
        ..stage((&metric.name, String::new()), (Vec::new(), None), origin)
    }])
}

/// The metric a conversion's base or conversion side reads: its measure as `model.measure`, or its metric, neither filtered nor filled.
fn conversion_input(
    side: &str,
    (measure, metric): (Option<&MfMeasureInput>, Option<&MfMetricInput>),
    measures: &[(String, String)],
) -> Result<String, (DiagnosticCode, String)> {
    let (name, filtered, filled): (String, bool, bool) = match (measure, metric) {
        (Some(measure), _) => (
            measure_reference(&measure.name, measures)?,
            measure.filter.is_some(),
            measure.join_to_timespine || measure.fill_nulls_with.is_some(),
        ),
        (None, Some(metric)) => (
            metric.name.clone(),
            metric.filter.is_some(),
            metric.offset_window.is_some() || metric.offset_to_grain.is_some(),
        ),
        (None, None) => {
            return Err((
                DiagnosticCode::InvalidMetric,
                format!("is a conversion without a {side} measure or metric"),
            ));
        }
    };
    if filtered || filled {
        return Err((
            DiagnosticCode::Unsupported,
            format!(
                "a conversion whose {side} input is filtered, filled or offset is not supported yet"
            ),
        ));
    }
    Ok(name)
}

/// The metric name an expression reads `input` by, and the hidden stage metric that filters or shifts it.
fn metric_input(
    metric: &str,
    role: &str,
    input: &MfMetricInput,
    origin: &Origin,
) -> Result<(String, Option<Metric>), (DiagnosticCode, String)> {
    let filters: Vec<String> = filters(input.filter.as_ref())?;
    let time_shift: Option<TimeShift> = match (&input.offset_window, &input.offset_to_grain) {
        (Some(_), Some(_)) => {
            return Err((
                DiagnosticCode::InvalidMetric,
                format!(
                    "input \"{}\" sets both offset_window and offset_to_grain",
                    input.name
                ),
            ));
        }
        (None, Some(grain)) => Some(TimeShift::StartOf(granularity(grain)?)),
        (Some(window), None) => {
            let (periods, unit) = window_periods(window)?;
            let periods: i32 = i32::try_from(periods).map_err(|_| {
                (
                    DiagnosticCode::InvalidMetric,
                    format!("offsets an input by {periods} periods"),
                )
            })?;
            Some(TimeShift::Offset {
                periods: -periods,
                unit,
            })
        }
        (None, None) => None,
    };
    if filters.is_empty() && time_shift.is_none() {
        return Ok((input.name.clone(), None));
    }
    let name: String = format!("{metric}__{role}");
    let mut helper: Metric = stage((&name, input.name.clone()), (filters, time_shift), origin);
    helper.hidden = true;
    Ok((name, Some(helper)))
}

fn stage(
    (name, input): (&str, String),
    (filters, time_shift): (Vec<String>, Option<TimeShift>),
    origin: &Origin,
) -> Metric {
    Metric {
        name: name.to_owned(),
        model: None,
        label: None,
        description: None,
        definition: MetricDefinition::Stage { metric: input },
        filters,
        stage: StageModifiers {
            time_shift,
            ..StageModifiers::default()
        },
        hidden: false,
        time_granularity: None,
        origin: origin.clone(),
    }
}

fn measure_reference(
    measure: &str,
    measures: &[(String, String)],
) -> Result<String, (DiagnosticCode, String)> {
    let models: Vec<&String> = measures
        .iter()
        .filter(|(name, _)| name == measure)
        .map(|(_, model)| model)
        .collect();
    match models.as_slice() {
        [model] => Ok(format!("{model}.{measure}")),
        [] => Err((
            DiagnosticCode::UnknownReference,
            format!("reads measure \"{measure}\", which no semantic model defines"),
        )),
        _ => Err((
            DiagnosticCode::DuplicateName,
            format!("reads measure \"{measure}\", which several semantic models define"),
        )),
    }
}

fn filters(filters: Option<&MfWhereFilters>) -> Result<Vec<String>, (DiagnosticCode, String)> {
    filters
        .into_iter()
        .flat_map(|filters| filters.where_filters.iter().flatten())
        .map(|filter| {
            translate_filter(&filter.where_sql_template)
                .map_err(|message| (DiagnosticCode::Unsupported, message))
        })
        .collect()
}

/// A window's count, which must be positive, and its granularity.
fn window_periods(window: &MfWindow) -> Result<(i64, Granularity), (DiagnosticCode, String)> {
    if window.count < 1 {
        return Err((
            DiagnosticCode::InvalidMetric,
            format!(
                "has a window of {} {}, which must be at least one period",
                window.count, window.granularity
            ),
        ));
    }
    Ok((window.count, granularity(&window.granularity)?))
}

fn granularity(word: &str) -> Result<Granularity, (DiagnosticCode, String)> {
    parse_granularity(word).ok_or_else(|| (DiagnosticCode::Unsupported, format!("granularity \"{word}\" is not a standard granularity, and custom granularities are not supported yet")))
}

/// The fill `join_to_timespine` and `fill_nulls_with` set, and a warning for a value that is no number or string.
fn time_spine_fill(
    join_to_timespine: bool,
    fill_nulls_with: Option<&serde_json::Value>,
) -> (Option<TimeSpineFill>, Vec<String>) {
    let mut warnings: Vec<String> = Vec::new();
    let value: Option<String> = match fill_nulls_with {
        None | Some(serde_json::Value::Null) => None,
        Some(serde_json::Value::Number(number)) => Some(number.to_string()),
        Some(serde_json::Value::String(text)) => Some(format!("'{}'", text.replace('\'', "''"))),
        Some(other) => {
            warnings.push(format!(
                "sets fill_nulls_with {other}, which is no number or string; sqlmetric ignores it"
            ));
            None
        }
    };
    let fill: Option<TimeSpineFill> =
        (join_to_timespine || value.is_some()).then_some(TimeSpineFill {
            join_to_time_spine: join_to_timespine,
            value,
        });
    (fill, warnings)
}
