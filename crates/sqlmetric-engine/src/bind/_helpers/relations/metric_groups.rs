//! The `GROUP BY` items of a grouped `SELECT` over a semantic view, each a dimension or an expression of one that gives each of its values a group of its own, such as the month buckets and text casts BI tools write, and the view column the metric query groups by to answer it, so that each of the query's rows is one group.

use crate::bind::models::{Bound, Expr, Grouping, Op, Unbound};
use crate::constants::{
    FEATURE_NOT_SUPPORTED, METRIC_TIME, NESTED_GRAINS, SUB_DAY_GRAINS, TIME_GRAINS, YEAR_GRAIN,
};
use crate::errors::EngineError;
use crate::execute::models::SemanticView;
use crate::values::models::{PgType, Value};

/// What a `GROUP BY` item makes of the dimension it reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    /// Metric time bucketed to a grain: as a timestamp, a date or text.
    Time(&'static str),
    /// A whole year, as a number or text.
    Year,
    /// A value kept one to one with the dimension's values.
    Value,
}

/// The dimensions the metric query groups by, each with the view columns a row of the query writes it into: each `GROUP BY` item's dimension, or the bucket of metric time at the grain it truncates its dimension to, written into the column the item reads, so the item computes the same group from the bucket as from any of the bucket's values. Refused for a metric, for an item that is none of these, and for a dimension two items read at two grains.
pub(crate) fn metric_groups(
    grouping: &Grouping,
    view: &SemanticView,
) -> Result<Vec<(String, Vec<usize>)>, Unbound> {
    let mut read_as: Vec<(usize, usize)> = Vec::new();
    for group in &grouping.groups {
        if let Expr::Column(index) = group.expr
            && let Some((name, _)) = view.columns.get(index)
            && view.metrics.contains(name)
        {
            return Err(refused(only_aggregated(view, name)));
        }
        let (dimension, target) = group_dimension(group, view).ok_or_else(|| {
            refused(format!(
                "a query on semantic view \"{}\" groups by its dimensions, or by date_trunc, EXTRACT(YEAR) or a cast of one",
                view.name
            ))
        })?;
        match read_as.iter().find(|(read, _)| *read == dimension) {
            Some((_, grouped)) if *grouped != target => {
                return Err(refused(format!(
                    "a query on semantic view \"{}\" groups by \"{}\" at one grain of metric time",
                    view.name, view.columns[dimension].0
                )));
            }
            Some(_) => {}
            None => read_as.push((dimension, target)),
        }
    }
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (dimension, target) in read_as {
        let name: &String = &view.columns[target].0;
        match groups.iter_mut().find(|(grouped, _)| grouped == name) {
            Some((_, columns)) => columns.push(dimension),
            None => groups.push((name.clone(), vec![dimension])),
        }
    }
    Ok(groups)
}

/// Why `metric` of `view` was read some other way than `aggregated_metric` reads it, naming the aggregates it takes: `SUM`, `MIN` of a minimum or of a metric with a row range, and `MAX` of a maximum or of a metric with a row range; why the metric has no range when it takes neither.
pub(crate) fn only_aggregated(view: &SemanticView, metric: &str) -> String {
    let named = |metrics: &[String]| metrics.iter().any(|each| each == metric);
    let ranged = |largest: bool| {
        view.row_ranges
            .iter()
            .any(|range| range.metric == metric && range.largest == largest)
    };
    let reads: &str = match (
        named(&view.minimums) || ranged(false),
        named(&view.maximums) || ranged(true),
    ) {
        (true, true) => "SUM, MIN or MAX, grouped by the view's dimensions",
        (true, false) => "SUM or MIN, grouped by the view's dimensions",
        (false, true) => "SUM or MAX, grouped by the view's dimensions",
        _ if view.row_filters.is_empty() => {
            "SUM, grouped by the view's dimensions; MIN and MAX read the range of a metric's values only on a view whose metrics read one model"
        }
        _ => {
            "SUM, grouped by the view's dimensions; it has no value on each of the view's rows, so MIN and MAX read no range of it"
        }
    };
    format!(
        "metric \"{metric}\" of semantic view \"{}\" can be read only through {reads}",
        view.name
    )
}

/// A refusal of a query over a semantic view, with `message`.
pub(crate) fn refused(message: String) -> Unbound {
    Unbound::Refused(EngineError::new(FEATURE_NOT_SUPPORTED, message))
}

/// The view column `group` reads and the one the metric query groups by to answer it: the dimension itself, or the bucket of metric time at the grain `group` truncates it to, of the dimension's type; none when `group` is no such expression.
fn group_dimension(group: &Bound, view: &SemanticView) -> Option<(usize, usize)> {
    let (dimension, key) = key(group, view)?;
    let grain: &str = match key {
        Key::Time(grain) => grain,
        Key::Year => YEAR_GRAIN,
        Key::Value => return Some((dimension, dimension)),
    };
    let bucket: String = format!("{METRIC_TIME}__{grain}");
    let target: usize = view.columns.iter().position(|(name, _)| *name == bucket)?;
    (view.columns[target].1.pg_type == view.columns[dimension].1.pg_type)
        .then_some((dimension, target))
}

/// The dimension `bound` reads and what it makes of it, when it keeps each value of its bucket apart.
fn key(bound: &Bound, view: &SemanticView) -> Option<(usize, Key)> {
    match &bound.expr {
        Expr::Column(index) => {
            let (name, _) = view.columns.get(*index)?;
            if view.metrics.contains(name) {
                return None;
            }
            let key: Key = match bucket_grain(name) {
                Some(grain) => Key::Time(grain),
                None => Key::Value,
            };
            Some((*index, key))
        }
        Expr::Cast(input) => {
            let (dimension, key) = key(input, view)?;
            let from: PgType = view.columns[dimension].1.pg_type;
            kept_apart(key, from, bound.sql_type.pg_type).then_some((dimension, key))
        }
        Expr::Call(op @ (Op::DateTrunc | Op::Extract | Op::DatePart), args) => {
            let [unit, argument] = args.as_slice() else {
                return None;
            };
            let unit: String = text_constant(unit)?.to_ascii_lowercase();
            let (dimension, Key::Time(grain)) = key(argument, view)? else {
                return None;
            };
            match op {
                Op::DateTrunc => truncated(grain, &unit).map(|grain| (dimension, Key::Time(grain))),
                _ if unit == YEAR_GRAIN && nests(grain, YEAR_GRAIN) => Some((dimension, Key::Year)),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The text of `bound` when it is a text constant, or a cast of one.
fn text_constant(bound: &Bound) -> Option<&str> {
    match &bound.expr {
        Expr::Constant(Value::Text(text)) => Some(text),
        Expr::Cast(input) => text_constant(input),
        _ => None,
    }
}

/// The grain of a metric time column, such as `month` for `metric_time__month`.
fn bucket_grain(column: &str) -> Option<&'static str> {
    let grain: &str = column.strip_prefix(METRIC_TIME)?.strip_prefix("__")?;
    TIME_GRAINS.iter().copied().find(|known| *known == grain)
}

/// The grain of a `grain` bucket truncated to `unit`: the unit when the bucket nests in it, the bucket's own grain when the unit is finer than a day, and none when buckets would merge across a unit's edge, such as weeks into months.
fn truncated(grain: &'static str, unit: &str) -> Option<&'static str> {
    if SUB_DAY_GRAINS.contains(&unit) {
        return Some(grain);
    }
    let unit: &'static str = TIME_GRAINS.iter().copied().find(|known| *known == unit)?;
    nests(grain, unit).then_some(unit)
}

/// Whether every `fine` bucket lies within one `coarse` bucket.
fn nests(fine: &str, coarse: &str) -> bool {
    NESTED_GRAINS
        .iter()
        .any(|(grain, coarser)| *grain == fine && coarser.contains(&coarse))
}

/// Whether a cast from `from` to `to` keeps the values `key` describes apart: a bucket of metric time, which starts at midnight, to a date, a timestamp with or without a time zone, or text; a year to a number or text; and any value to its own type, or to text but a float, whose text can join two values and part two equal ones, as `-0` and `0`.
fn kept_apart(key: Key, from: PgType, to: PgType) -> bool {
    let text: bool = to == PgType::Text;
    match key {
        Key::Time(_) => {
            text || matches!(to, PgType::Date | PgType::Timestamp | PgType::TimestampTz)
        }
        Key::Year => {
            text || matches!(
                to,
                PgType::Int4 | PgType::Int8 | PgType::Float8 | PgType::Numeric
            )
        }
        Key::Value => (text && !matches!(from, PgType::Float4 | PgType::Float8)) || from == to,
    }
}
