//! One aggregate metric as two CTEs: its rows with every column the query reads, then their aggregation.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::expressions::main::rename_references::rename_references;
use crate::graph::models::JoinStep;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::TimeSpine;
use crate::ir::models::{
    Dimension, Entity, NonAdditiveDimension, SemanticModel, SemanticProject, WindowChoice,
};
use crate::ir::types::{Aggregation, Grain, Granularity, TimeShift};
use crate::planner::_helpers::aggregates::{aggregate_sql, interpolated_type, ranked_source};
use crate::planner::_helpers::inputs::model_named;
use crate::planner::_helpers::paths::join_steps;
use crate::planner::_helpers::shape::planned_query;
use crate::planner::_helpers::shape::{input_columns, regrouped};
use crate::planner::_helpers::shifts::{
    cumulative_ctes, fill_cte, offset_cte, shifted_rows_cte, spine_periods,
};
use crate::planner::_helpers::sources::{
    Sources, attributed_rows, property_expression, single_key, truncated,
};
use crate::planner::_helpers::time::window_conditions;
use crate::planner::_helpers::view::key_part;
use crate::planner::constants::{CONVERSION_ENTITY, CONVERSION_ORDER, CONVERSION_TIME, SPINE_DAY};
use crate::planner::models::{
    BaseInput, ConversionRead, QueryShape, SplitFilters, TimeReads, ValueType,
};
use crate::planner::models::{MetricQuery, PlannedQuery};
use crate::resolve::main::metric_reference::metric_reference;
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::models::DimensionTarget;

/// The column of the value a metric aggregates.
pub(crate) const VALUE: &str = "__value";

/// The column of the time a semi-additive metric keeps one value of.
const WINDOW_TIME: &str = "__window_time";

/// The CTEs of every input, named `b0`.. in order, the warehouse relations they read, sorted, and the inputs that cannot be computed.
pub(crate) fn all_input_ctes(
    project: &SemanticProject,
    inputs: &[&BaseInput<'_>],
    shape: &QueryShape,
) -> (Vec<String>, Vec<String>, Vec<Diagnostic>) {
    let mut ctes: Vec<String> = Vec::new();
    let mut reads: Vec<String> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for (index, input) in inputs.iter().enumerate() {
        match grained_input_ctes(project, input, shape, &format!("b{index}")) {
            Ok((sql, relations)) => {
                ctes.push(sql);
                reads.extend(relations);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    reads.sort();
    reads.dedup();
    (ctes, reads, diagnostics)
}

/// The CTEs computing `input` as column `<name>`, grouped by the dimensions its grain keeps; one it adds is grouped by first and aggregated back.
fn grained_input_ctes(
    project: &SemanticProject,
    input: &BaseInput<'_>,
    shape: &QueryShape,
    name: &str,
) -> Result<(String, Vec<String>), Diagnostic> {
    let Some(Grain::Include { dimensions, agg }) = &input.grain else {
        let kept: QueryShape = regrouped(
            project,
            shape,
            input_columns(project, input, &shape.group_by),
        );
        return input_ctes(project, input, &kept, name);
    };
    let added = dimensions
        .iter()
        .filter(|dimension| !shape.group_by.contains(dimension));
    let finer: Vec<String> = shape.group_by.iter().chain(added).cloned().collect();
    let fine: String = format!("{name}_fine");
    let (sql, relations) = input_ctes(project, input, &regrouped(project, shape, finer), &fine)?;
    let value: String = aggregate_sql(*agg, &format!("f.{}", quoted(&fine)), ValueType::Other);
    let from: String = format!("{fine} AS f WHERE f.{}", quoted(&present(&fine)));
    let mut selected: Vec<String> = shape
        .group_by
        .iter()
        .map(|reference| format!("f.{}", quoted(reference)))
        .collect();
    selected.push(format!("{value} AS {}", quoted(name)));
    selected.push(format!("TRUE AS {}", quoted(&present(name))));
    let mut back: String = format!("SELECT {}\nFROM {from}", selected.join(", "));
    if !shape.group_by.is_empty() {
        back.push_str("\nGROUP BY ALL");
    }
    Ok((format!("{sql},\n{name} AS (\n{back}\n)"), relations))
}
/// The CTEs `<name>_rows` and `<name>` computing `input` as column `<name>`, grouped by the query's dimensions, and the relations they read.
pub(crate) fn input_ctes(
    project: &SemanticProject,
    input: &BaseInput<'_>,
    shape: &QueryShape,
    name: &str,
) -> Result<(String, Vec<String>), Diagnostic> {
    let home_time: Option<(String, Granularity)> = home_time(input)?;
    let own_granularity: Option<Granularity> = home_time.as_ref().map(|(_, own)| *own);
    let mut rows: Rows<'_, '_> = Rows {
        project,
        input,
        sources: Sources::new(project, input.model, home_time),
        items: Vec::new(),
        default_grain: shape.default_grain,
        own_grain: own_granularity,
        metric_filters: shape.metric_filters,
        row_filters: shape.row_filters.clone(),
    };
    for reference in &shape.group_by {
        let sql: String = rows.group_by_sql(reference)?;
        rows.push(reference, sql);
    }
    match &input.conversion {
        Some(conversion) => rows.push_conversion_keys(conversion)?,
        None => {
            let value: String = rows.sources.column(0, &input.aggregate.expr);
            rows.push(VALUE, value);
        }
    }
    let shift: Option<TimeShift> = input
        .time_shift
        .filter(|shift| !(matches!(shift, TimeShift::Cumulative) && shape.metric_time.is_empty()));
    let join_spine: bool = input
        .fill
        .as_ref()
        .is_some_and(|fill| fill.join_to_time_spine)
        && !shape.metric_time.is_empty();
    let spine: Option<&TimeSpine> = project.time_spine.as_ref();
    let SplitFilters {
        mut conditions,
        spine_filters,
        row_filters,
    } = split_filters(&mut rows, input, (spine, shift.is_some(), join_spine))?;
    let shape: &QueryShape = &QueryShape {
        spine_filters,
        ..shape.clone()
    };
    let cumulative: bool = matches!(
        shift,
        Some(TimeShift::ToDate(_) | TimeShift::Rolling { .. } | TimeShift::Cumulative)
    );
    let reads_days: bool = match shift {
        Some(TimeShift::Offset { unit, .. }) => shape.finest.is_some_and(|finest| unit < finest),
        Some(TimeShift::StartOf(_)) => shape.finest == Some(Granularity::Week),
        _ => false,
    };
    let mixed_week: bool = shape.finest == Some(Granularity::Week)
        && shape
            .metric_time
            .iter()
            .any(|(_, grain)| *grain > Granularity::Week);
    if shift.is_some() || join_spine {
        let problem: Option<(DiagnosticCode, &str)> = if spine.is_none() {
            Some((
                DiagnosticCode::MissingTimeSpine,
                "it reads through the time spine, and the project has none",
            ))
        } else if input.aggregate.non_additive.is_some()
            && (join_spine
                || reads_days
                || !matches!(
                    shift,
                    Some(TimeShift::Offset { .. } | TimeShift::StartOf(_))
                ))
        {
            Some((
                DiagnosticCode::Unsupported,
                "a cumulative window, a fill, an offset finer than the query's grain or a start of a \
                 period by week of a semi-additive metric is not supported yet",
            ))
        } else if shape.metric_time.is_empty() {
            Some((
                DiagnosticCode::Unsupported,
                "a time shift needs the query to group by metric_time",
            ))
        } else if matches!(
            shift,
            Some(TimeShift::StartOf(grain)) if shape.finest.is_some_and(|finest| grain < finest)
        ) {
            Some((
                DiagnosticCode::Unsupported,
                "a start of a period finer than the query's grain is not supported yet; group by \
                 metric time at that grain or finer",
            ))
        } else if row_filters.iter().any(|filter| {
            rows.time_reads(filter)
                .is_ok_and(|reads| reads.metric_time || reads.aggregated_time)
        }) {
            Some((
                DiagnosticCode::Unsupported,
                "a filter on metric time through a time shift or a fill to the time spine is not \
                 supported yet, unless it reads only metric time and comes from the query or a \
                 metric at or above the shift",
            ))
        } else {
            None
        };
        if let Some((code, message)) = problem {
            return Err(rows.error(code, message.to_owned()));
        }
        if mixed_week && !cumulative {
            return Err(rows.error(DiagnosticCode::Unsupported, week_mix(shape)));
        }
    }
    let step: Granularity = own_granularity.unwrap_or(Granularity::Day);
    if cumulative || reads_days {
        let finer_than_spine: bool = spine.is_some_and(|spine| step < spine.granularity);
        let weeks_across_periods: bool =
            step == Granularity::Week && shape.finest.is_some_and(|finest| finest > step);
        if (reads_days && step != Granularity::Day) || finer_than_spine || weeks_across_periods {
            return Err(rows.error(
                DiagnosticCode::Unsupported,
                "an offset finer than the query's grain or a start of a period by week over a metric \
                 whose time is not daily, or a cumulative window over a metric finer than the time \
                 spine or weekly by a coarser grain, is not supported yet"
                    .to_owned(),
            ));
        }
        let day: String = rows.sources.metric_time(Some(step)).unwrap_or_default();
        rows.push(SPINE_DAY, day);
    }
    if join_spine && !cumulative && shape.group_by.len() != shape.metric_time.len() {
        return Err(rows.error(
            DiagnosticCode::Unsupported,
            "a fill to the time spine with group-bys other than metric_time is not supported yet"
                .to_owned(),
        ));
    }
    if cumulative && rows.sources.joins_versions() {
        return Err(rows.error(
            DiagnosticCode::Unsupported,
            "a cumulative window over a dimension of a model with versions is not supported yet"
                .to_owned(),
        ));
    }
    let window: Option<String> = match &input.aggregate.non_additive {
        Some(non_additive) => Some(rows.semi_additive_window(non_additive, shape, name)?),
        None => None,
    };
    if shift.is_none() && (shape.window.start.is_some() || shape.window.end.is_some()) {
        let (time, own) = rows
            .sources
            .metric_time(None)
            .zip(own_granularity)
            .ok_or_else(|| {
                rows.error(
                    DiagnosticCode::InvalidTime,
                    "the query reads a window of metric time, but the metric has no time dimension"
                        .to_owned(),
                )
            })?;
        let grain: Granularity = shape.finest.or(shape.default_grain).unwrap_or(own);
        conditions.extend(window_conditions(&time, &shape.window, grain, own));
    }
    let items: Vec<String> = rows
        .items
        .iter()
        .map(|(alias, sql)| format!("{sql} AS {}", quoted(alias)))
        .collect();
    let mut rows_sql: String = format!("SELECT {}\n{}", items.join(", "), rows.sources.sql()?);
    if !conditions.is_empty() {
        rows_sql.push_str(&format!("\nWHERE {}", conditions.join(" AND ")));
    }
    let rows_cte: String = rows.rows_ctes((&shape.group_by, name), &rows_sql)?;
    let mut relations: Vec<String> = rows
        .sources
        .relations()
        .map(str::to_owned)
        .chain(
            input
                .conversion
                .as_ref()
                .map(|conversion| conversion.model.relation.clone()),
        )
        .collect();
    let (agg, value_type): (Aggregation, ValueType) = aggregated_value(input)
        .map_err(|message| rows.error(DiagnosticCode::UnknownType, message))?;
    let ranking = (agg, value_type);
    let value_column: String = format!("r.{}", quoted(VALUE));
    let value: String = aggregate_sql(agg, &value_column, value_type);
    let partition: Vec<String> = shape
        .group_by
        .iter()
        .map(|reference| format!("r.{}", quoted(reference)))
        .collect();
    let rows_source = |window: Option<&str>| {
        let joined: String = window.map_or_else(String::new, |window| format!("\n{window}"));
        ranked_source(
            &format!("{name}_rows AS r{joined}"),
            (&value_column, &partition),
            ranking,
        )
    };
    let Some(spine) = spine.filter(|_| shift.is_some() || join_spine) else {
        let aggregate: String =
            aggregate_cte(shape, name, (&value, &rows_source(window.as_deref())));
        return Ok((
            format!("{rows_cte},\n{name} AS (\n{aggregate}\n)"),
            relations,
        ));
    };
    relations.push(spine.relation.clone());
    let sql: String = match shift {
        Some(read @ (TimeShift::Offset { .. } | TimeShift::StartOf(_))) if reads_days => {
            let from: String = ranked_source(
                &format!("{name}_shifted AS r"),
                (&value_column, &partition),
                ranking,
            );
            format!(
                "{rows_cte},\n{},\n{name} AS (\n{}\n)",
                shifted_rows_cte(spine, (shape, name), read),
                aggregate_cte(shape, name, (&value, &from))
            )
        }
        Some(read @ (TimeShift::Offset { .. } | TimeShift::StartOf(_))) => {
            let aggregate: String =
                aggregate_cte(shape, name, (&value, &rows_source(window.as_deref())));
            format!(
                "{rows_cte},\n{name}_agg AS (\n{aggregate}\n),\n{},\n{}",
                spine_periods(spine, shape, name),
                offset_cte(shape, name, read)
            )
        }
        Some(other) => format!(
            "{rows_cte},\n{}",
            cumulative_ctes(
                (spine, step),
                (shape, name),
                (other, input.period_agg, join_spine),
                (value, ranking)
            )
        ),
        None => {
            let aggregate: String = aggregate_cte(shape, name, (&value, &rows_source(None)));
            format!(
                "{rows_cte},\n{name}_agg AS (\n{aggregate}\n),\n{},\n{}",
                spine_periods(spine, shape, name),
                fill_cte(shape, name)
            )
        }
    };
    Ok((sql, relations))
}

/// `input`'s filters as conditions on its rows, as conditions on the spine for those reading only metric time after its shift or fill, and the filters left on its rows; its view's filters always restrict its rows too.
fn split_filters<'input>(
    rows: &mut Rows<'_, '_>,
    input: &'input BaseInput<'_>,
    (spine, shifted, join_spine): (Option<&TimeSpine>, bool, bool),
) -> Result<SplitFilters<'input>, Diagnostic> {
    let mut conditions: Vec<String> = Vec::new();
    let mut spine_filters: Vec<String> = Vec::new();
    let mut row_filters: Vec<&String> = Vec::new();
    for (index, filter) in input.filters.iter().enumerate() {
        let after_shift: bool = (shifted || join_spine) && index < input.shifted_filters;
        let reads: TimeReads = rows.time_reads(filter)?;
        let on_spine: bool = after_shift && reads.metric_time && !reads.other;
        match spine.filter(|_| on_spine) {
            Some(spine) => spine_filters.push(rows.spine_condition(filter, spine)?),
            None => row_filters.push(filter),
        }
        if on_spine && shifted && index >= input.view_filters {
            continue;
        }
        let condition: String = rows.filter(filter, index < input.query_filters)?;
        conditions.push(format!("({condition}\n)"));
    }
    Ok(SplitFilters {
        conditions,
        spine_filters,
        row_filters,
    })
}

/// The refusal of an offset or fill grouped by week together with a coarser metric-time grain, naming both and how to ask instead.
fn week_mix(shape: &QueryShape) -> String {
    let named = |week: bool| -> String {
        shape
            .metric_time
            .iter()
            .filter(|(_, grain)| (*grain == Granularity::Week) == week)
            .map(|(reference, _)| format!("\"{reference}\""))
            .collect::<Vec<String>>()
            .join(" and ")
    };
    let (week, coarser) = (named(true), named(false));
    format!(
        "an offset or fill grouped by {week} together with {coarser} is not supported, because \
         weeks cross the boundaries of the coarser periods; query by {week} alone, or by {coarser} alone"
    )
}

/// The aggregation of `from`, the rows of input CTE `<name>` as alias `r`, as column `<name>`.
fn aggregate_cte(shape: &QueryShape, name: &str, (value, from): (&str, &str)) -> String {
    let mut selected: Vec<String> = shape
        .group_by
        .iter()
        .map(|reference| format!("r.{}", quoted(reference)))
        .collect();
    selected.push(format!("{value} AS {}", quoted(name)));
    selected.push(format!("TRUE AS {}", quoted(&present(name))));
    let mut aggregate: String = format!("SELECT {}\nFROM {from}", selected.join(", "));
    if !shape.group_by.is_empty() {
        aggregate.push_str("\nGROUP BY ALL");
    }
    aggregate
}

/// The column that is true on the groups the input CTE `name` has a row for.
pub(crate) fn present(name: &str) -> String {
    format!("{name}__present")
}

/// `name` as a quoted identifier.
pub(crate) fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// The aggregation `input` applies to its values and their type: its conversion's for a conversion.
fn aggregated_value(input: &BaseInput<'_>) -> Result<(Aggregation, ValueType), String> {
    let (aggregate, model) = match &input.conversion {
        Some(conversion) => (conversion.aggregate, conversion.model),
        None => (input.aggregate, input.model),
    };
    let value_type: ValueType = interpolated_type(model, (aggregate.agg, &aggregate.expr))?;
    Ok((aggregate.agg, value_type))
}

/// The expression and granularity of the time dimension `input` aggregates over, if it has one.
pub(crate) fn home_time(
    input: &BaseInput<'_>,
) -> Result<Option<(String, Granularity)>, Diagnostic> {
    let model: &SemanticModel = input.model;
    let Some(name) = input
        .aggregate
        .time_dimension
        .as_ref()
        .or(model.default_time_dimension.as_ref())
    else {
        return Ok(None);
    };
    match time_dimension(model, name) {
        Some(time) => Ok(Some(time)),
        None => Err(Diagnostic::error(
            DiagnosticCode::InvalidTime,
            format!(
                "metric \"{}\" aggregates over \"{name}\", which is not a time dimension of model \"{}\"",
                input.metric, model.name
            ),
            Some(input.origin),
        )),
    }
}

/// The dimension `name` of `model`.
fn dimension_named<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model Dimension> {
    model
        .dimensions
        .iter()
        .find(|dimension| dimension.name == name)
}

/// The entity `name` of `model`.
fn entity_named<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model Entity> {
    model.entities.iter().find(|entity| entity.name == name)
}

/// The expression and granularity of `model`'s time dimension `name`.
fn time_dimension(model: &SemanticModel, name: &str) -> Option<(String, Granularity)> {
    let dimension: &Dimension = dimension_named(model, name)?;
    Some((dimension.expr.clone(), dimension.time_granularity?))
}

/// The columns one aggregate metric's rows carry, and the sources they are read from.
struct Rows<'project, 'input> {
    project: &'project SemanticProject,
    input: &'input BaseInput<'project>,
    sources: Sources<'project>,
    items: Vec<(String, String)>,
    default_grain: Option<Granularity>,
    own_grain: Option<Granularity>,
    metric_filters: bool,
    row_filters: Vec<String>,
}

impl Rows<'_, '_> {
    /// Adds column `alias` holding `sql`, unless the rows carry it already.
    fn push(&mut self, alias: &str, sql: String) {
        if !self.items.iter().any(|(existing, _)| existing == alias) {
            self.items.push((alias.to_owned(), sql));
        }
    }

    /// The CTE `<name>_rows` over `rows_sql`: the rows themselves, or for a conversion the conversion rows attributed to them through `<name>_base`.
    fn rows_ctes(
        &self,
        (group_by, name): (&[String], &str),
        rows_sql: &str,
    ) -> Result<String, Diagnostic> {
        let Some(conversion) = &self.input.conversion else {
            return Ok(format!("{name}_rows AS (\n{rows_sql}\n)"));
        };
        let base: String = format!("{name}_base");
        let attributed: String = attributed_rows(
            (&base, group_by),
            (
                conversion.model,
                &truncated(conversion.grain, &conversion.time),
                &conversion.aggregate.expr,
            ),
            conversion.metric,
        )
        .map_err(|message| self.error(DiagnosticCode::InvalidMetric, message))?;
        Ok(format!(
            "{base} AS (\n{rows_sql}\n),\n{name}_rows AS (\n{attributed}\n)"
        ))
    }

    /// The columns a conversion attributes its conversion rows by: the base row's entity key, its time at the comparison grain and its own, and its constant properties.
    fn push_conversion_keys(&mut self, conversion: &ConversionRead<'_>) -> Result<(), Diagnostic> {
        let model: &SemanticModel = self.input.model;
        let invalid =
            |rows: &Self, message: String| rows.error(DiagnosticCode::InvalidMetric, message);
        let key: &str = single_key(model, &conversion.metric.entity)
            .map_err(|message| invalid(self, message))?;
        let entity: String = self.sources.column(0, key);
        self.push(CONVERSION_ENTITY, entity);
        let time: String = self
            .sources
            .metric_time(Some(conversion.grain))
            .unwrap_or_default();
        self.push(CONVERSION_TIME, time);
        let own_time: String = home_time(self.input)?
            .map(|(time, _)| time)
            .unwrap_or_default();
        let order: String = self.sources.column(0, &own_time);
        self.push(CONVERSION_ORDER, order);
        for (index, property) in conversion.metric.constant_properties.iter().enumerate() {
            let expression: &str = property_expression(model, &property.base)
                .map_err(|message| invalid(self, message))?;
            let column: String = self.sources.column(0, expression);
            self.push(&format!("__conversion_p{index}"), column);
        }
        Ok(())
    }

    /// An error about this metric.
    fn error(&self, code: DiagnosticCode, message: String) -> Diagnostic {
        Diagnostic::error(
            code,
            format!("metric \"{}\": {message}", self.input.metric),
            None,
        )
    }

    /// The dimension `reference` names, read from this metric's model.
    fn target(&self, reference: &str) -> Result<DimensionTarget, Diagnostic> {
        resolve_dimension(self.project, reference, &[self.input.model.name.as_str()])
            .map_err(|message| self.error(DiagnosticCode::UnknownReference, message))
    }

    /// The SQL reading the group-by `reference` on this metric's rows, a dimension or one part of a composite entity key.
    fn group_by_sql(&mut self, reference: &str) -> Result<String, Diagnostic> {
        let unresolved: Diagnostic = match self.target(reference) {
            Ok(target) => return self.dimension_sql(reference, &target),
            Err(unresolved) => unresolved,
        };
        let home: &[&str] = &[self.input.model.name.as_str()];
        let Some((entity_reference, part)) = key_part(self.project, reference, home) else {
            return Err(unresolved);
        };
        let Ok(DimensionTarget::Model {
            model,
            name,
            entity_path,
            ..
        }) = self.target(&entity_reference)
        else {
            return Err(unresolved);
        };
        let index: usize = self.joined(reference, (&model, &entity_path))?;
        let key: Option<String> = self
            .sources
            .model(index)
            .and_then(|read| entity_named(read, &name))
            .and_then(|entity| entity.key.get(part).cloned());
        match key {
            Some(key) => Ok(self.sources.column(index, &key)),
            None => Err(unresolved),
        }
    }

    /// The index of the source reading `model`, joined to this metric's rows along `entity_path`.
    fn joined(
        &mut self,
        reference: &str,
        (model, entity_path): (&String, &[String]),
    ) -> Result<usize, Diagnostic> {
        let steps: Vec<JoinStep> = join_steps(
            self.project,
            (&self.input.model.name, model),
            entity_path,
            reference,
        )
        .map_err(|(code, message)| self.error(code, message))?;
        self.sources
            .joined(&steps)
            .map_err(|message| self.error(DiagnosticCode::InvalidEntity, message))
    }

    /// The SQL reading `target` on this metric's rows, joining the models on its path.
    fn dimension_sql(
        &mut self,
        reference: &str,
        target: &DimensionTarget,
    ) -> Result<String, Diagnostic> {
        let (model, name, entity_path, granularity) = match target {
            DimensionTarget::MetricTime { granularity } => {
                let grain: Option<Granularity> = granularity.or(self.default_grain);
                if let (Some(grain), Some(own)) = (grain, self.own_grain)
                    && grain < own
                {
                    return Err(self.error(
                        DiagnosticCode::InvalidTime,
                        format!(
                            "\"{reference}\" asks for {}, but the metric's time is only as fine as {}",
                            granularity_name(grain),
                            granularity_name(own)
                        ),
                    ));
                }
                return self.sources.metric_time(grain).ok_or_else(|| {
                    self.error(
                        DiagnosticCode::InvalidTime,
                        format!("\"{reference}\" needs a time dimension, and the metric has none"),
                    )
                });
            }
            DimensionTarget::Model {
                model,
                name,
                entity_path,
                granularity,
            } => (model, name, entity_path, granularity),
        };
        let index: usize = self.joined(reference, (model, entity_path))?;
        let read: Option<&SemanticModel> = self.sources.model(index);
        if let Some(dimension) = read.and_then(|read| dimension_named(read, name)) {
            let column: String = self.sources.column(index, &dimension.expr);
            return Ok(match dimension.time_granularity {
                Some(own) => truncated(granularity.unwrap_or(own), &column),
                None => column,
            });
        }
        match read.and_then(|read| entity_named(read, name)) {
            Some(entity) => match entity.key.as_slice() {
                [key] => Ok(self.sources.column(index, key)),
                _ => Err(self.error(
                    DiagnosticCode::Unsupported,
                    format!("\"{reference}\" groups by an entity with a composite key"),
                )),
            },
            None => Err(self.error(
                DiagnosticCode::UnknownReference,
                format!("\"{reference}\" names nothing on model \"{model}\""),
            )),
        }
    }

    /// `filter` over the joined sources, each dimension it names read as SQL; an ungrained `metric_time` reads at the query's default grain in a query filter, as MetricFlow reads it, and at the model's own grain in a metric's own filter; in a metric's own filter, other single names are model columns.
    fn filter(&mut self, filter: &str, from_query: bool) -> Result<String, Diagnostic> {
        let references = expression_references(filter).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })?;
        let mut renames: Vec<(String, String)> = Vec::new();
        for reference in references {
            let dotted: String = reference.dotted();
            let sql: String = match (self.target(&dotted), reference.parts.as_slice()) {
                (Ok(_), _) if metric_reference(self.project, &dotted).is_some() => {
                    return Err(self.error(
                        DiagnosticCode::DuplicateName,
                        format!(
                            "\"{dotted}\" names both a dimension and a metric per entity; rename one of them"
                        ),
                    ));
                }
                (Ok(DimensionTarget::MetricTime { granularity: None }), _) => {
                    let own = DimensionTarget::MetricTime {
                        granularity: match from_query {
                            true => self.default_grain.or(self.own_grain),
                            false => self.own_grain,
                        },
                    };
                    self.dimension_sql(&dotted, &own)?
                }
                (Ok(target), _) => self.dimension_sql(&dotted, &target)?,
                (Err(unresolved), parts) => match self.metric_filter(&dotted)? {
                    Some(sql) => sql,
                    None => match parts {
                        [column] if !from_query => self.sources.column(0, column),
                        _ => return Err(unresolved),
                    },
                },
            };
            renames.push((dotted, format!("({sql})")));
        }
        rename_references(filter, &renames).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })
    }

    /// The column holding the metric `reference` names as `<entity>__<metric>`, aggregated per entity over all time and joined on the entity's key, or none when it names no metric. Refused where `metric_filters` is false, unless `row_filters` lists it.
    fn metric_filter(&mut self, reference: &str) -> Result<Option<String>, Diagnostic> {
        let Some((entity, metric)) = metric_reference(self.project, reference) else {
            return Ok(None);
        };
        if !self.metric_filters && !self.row_filters.iter().any(|each| each == reference) {
            return Err(self.error(
                DiagnosticCode::Unsupported,
                format!(
                    "\"{reference}\" filters by a metric, which is not supported yet in a semantic view's query or inside another metric filter"
                ),
            ));
        }
        let Ok(target) = self.target(entity) else {
            return Ok(None);
        };
        let is_entity: bool = matches!(&target, DimensionTarget::Model { model, name, .. }
            if model_named(self.project, model).and_then(|model| entity_named(model, name)).is_some());
        if !is_entity {
            return Err(self.error(
                DiagnosticCode::Unsupported,
                format!("\"{reference}\" filters by a metric grouped by \"{entity}\", which is not an entity"),
            ));
        }
        let key: String = self.dimension_sql(entity, &target)?;
        let query: MetricQuery = MetricQuery {
            metrics: vec![metric.to_owned()],
            group_by: vec![entity.to_owned()],
            ..MetricQuery::default()
        };
        let planned: PlannedQuery =
            planned_query(self.project, &query, false).map_err(|diagnostics| {
                let reasons: Vec<String> = diagnostics.into_iter().map(|d| d.message).collect();
                self.error(
                    DiagnosticCode::InvalidMetric,
                    format!(
                        "\"{reference}\" filters by a metric that cannot be computed: {}",
                        reasons.join("; ")
                    ),
                )
            })?;
        let alias: String = self
            .sources
            .metric_joined((planned.sql, planned.reads), (&key, entity));
        Ok(Some(format!("{alias}.{}", quoted(metric))))
    }

    /// Which kinds of dimension `filter` reads: metric time, the time dimension this metric aggregates over, or others.
    fn time_reads(&self, filter: &str) -> Result<TimeReads, Diagnostic> {
        let model: &SemanticModel = self.input.model;
        let aggregated_over: Option<&String> = self
            .input
            .aggregate
            .time_dimension
            .as_ref()
            .or(model.default_time_dimension.as_ref());
        let references = expression_references(filter).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })?;
        let mut reads: TimeReads = TimeReads::default();
        for reference in references {
            match self.target(&reference.dotted()) {
                Ok(DimensionTarget::MetricTime { .. }) => reads.metric_time = true,
                Ok(DimensionTarget::Model {
                    model: owner, name, ..
                }) if owner == model.name && aggregated_over == Some(&name) => {
                    reads.aggregated_time = true;
                    reads.other = true;
                }
                _ => reads.other = true,
            }
        }
        Ok(reads)
    }

    /// `filter`, which reads only metric time, over the spine's rows as alias `s`, each metric time read at its grain.
    fn spine_condition(&self, filter: &str, spine: &TimeSpine) -> Result<String, Diagnostic> {
        let time: String = format!("CAST(s.{} AS TIMESTAMP)", quoted(&spine.column));
        let mut renames: Vec<(String, String)> = Vec::new();
        for reference in expression_references(filter).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })? {
            let dotted: String = reference.dotted();
            if let Ok(DimensionTarget::MetricTime { granularity }) = self.target(&dotted) {
                let grain: Granularity =
                    granularity.or(self.own_grain).unwrap_or(spine.granularity);
                renames.push((
                    dotted,
                    format!("(DATE_TRUNC('{}', {time}))", granularity_name(grain)),
                ));
            }
        }
        rename_references(filter, &renames).map_err(|error| {
            self.error(
                DiagnosticCode::InvalidExpression,
                format!("filter \"{filter}\" is not valid SQL: {error}"),
            )
        })
    }

    /// The join keeping only rows at the first or last time of `non_additive` in each window.
    fn semi_additive_window(
        &mut self,
        non_additive: &NonAdditiveDimension,
        shape: &QueryShape,
        name: &str,
    ) -> Result<String, Diagnostic> {
        let model: &SemanticModel = self.input.model;
        let time: (String, Granularity) = time_dimension(model, &non_additive.dimension)
            .ok_or_else(|| {
                self.error(
                    DiagnosticCode::InvalidTime,
                    format!(
                        "it keeps one value of \"{}\", which is not a time dimension of model \"{}\"",
                        non_additive.dimension, model.name
                    ),
                )
            })?;
        let time_column: String = self.sources.column(0, &time.0);
        self.push(WINDOW_TIME, truncated(time.1, &time_column));
        let aggregated_over: Option<&String> = self
            .input
            .aggregate
            .time_dimension
            .as_ref()
            .or(model.default_time_dimension.as_ref());
        let windows_metric_time: bool = aggregated_over == Some(&non_additive.dimension);
        let mut keys: Vec<String> = Vec::new();
        for reference in &shape.group_by {
            let matches: bool = match self.target(reference) {
                Ok(DimensionTarget::MetricTime { .. }) => windows_metric_time,
                Ok(DimensionTarget::Model {
                    model: owner,
                    name: dimension,
                    ..
                }) => owner == model.name && dimension == non_additive.dimension,
                Err(_) => false,
            };
            if matches {
                keys.push(reference.clone());
                break;
            }
        }
        for entity_name in &non_additive.window_groupings {
            let key: String = match entity_named(model, entity_name) {
                Some(entity) if entity.key.len() == 1 => {
                    entity.key.first().cloned().unwrap_or_default()
                }
                _ => {
                    return Err(self.error(
                        DiagnosticCode::InvalidEntity,
                        format!(
                            "it keeps one value per \"{entity_name}\", which is no single-key entity of model \"{}\"",
                            model.name
                        ),
                    ));
                }
            };
            let alias: String = format!("__window_entity_{entity_name}");
            let column: String = self.sources.column(0, &key);
            self.push(&alias, column);
            keys.push(alias);
        }
        let choice: &str = match non_additive.keep {
            WindowChoice::Min => "MIN",
            WindowChoice::Max => "MAX",
        };
        let mut selected: Vec<String> = keys.iter().map(|key| quoted(key)).collect();
        selected.push(format!(
            "{choice}({}) AS {}",
            quoted(WINDOW_TIME),
            quoted(WINDOW_TIME)
        ));
        let mut conditions: Vec<String> = vec![format!(
            "r.{} = w.{}",
            quoted(WINDOW_TIME),
            quoted(WINDOW_TIME)
        )];
        conditions.extend(
            keys.iter()
                .map(|key| format!("r.{} = w.{}", quoted(key), quoted(key))),
        );
        let grouped: &str = if keys.is_empty() { "" } else { " GROUP BY ALL" };
        Ok(format!(
            "INNER JOIN (SELECT {} FROM {name}_rows{grouped}) AS w ON {}",
            selected.join(", "),
            conditions.join(" AND ")
        ))
    }
}
