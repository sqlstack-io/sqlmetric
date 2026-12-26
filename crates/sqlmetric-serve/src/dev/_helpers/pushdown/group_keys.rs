//! Group-bys over a semantic view: a dimension by name, or an expression of one dimension that gives each of its values a group of its own, such as the month buckets and text casts BI tools write.

use datafusion::arrow::datatypes::DataType;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, Result};
use datafusion::logical_expr::{Cast, Expr, TryCast};

use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::constants::{
    DATE_PART, DATE_TRUNC, EXTRACT, FLOAT_TEXT, METRIC_TIME, NESTED_GRAINS, SUB_DAY_GRAINS,
    TIME_GRAINS, YEAR_GRAIN,
};

/// What a group-by expression is, over the dimension it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Key {
    /// Metric time bucketed to `grain`: as a timestamp, a date or text.
    Time { grain: &'static str },
    /// A whole year, as a number or text.
    Year,
    /// Text, a number or another value, kept one-to-one with the dimension's values.
    Value,
}

/// The dimension the metric scan groups by for `group`, and `group` rewritten to read that dimension, so each row of the scan falls in a group of its own: a dimension by name, a cast of one that keeps its values apart, or metric time truncated or reduced to its year, which reads metric time at that grain. Each keeps its own expression's name, so two that read one bucket, such as a month of days and a month of months, stay two fields. Fails for anything else, and for a metric.
pub(crate) fn group_key(group: &Expr, view: &ViewTable) -> Result<(String, Expr), String> {
    let expression: Expr = group.clone().unalias();
    if let Expr::Column(column) = &expression
        && view.is_metric(&column.name)
    {
        return Err(only_aggregated(&view.name, &column.name));
    }
    let shown: Expr = expression
        .clone()
        .transform(|node: Expr| match node {
            Expr::ScalarFunction(call) if call.func.name() == EXTRACT => match call.args.as_slice()
            {
                [part, _, _] => Ok(Transformed::yes(part.clone())),
                _ => Ok(Transformed::no(Expr::ScalarFunction(call))),
            },
            other => Ok(Transformed::no(other)),
        })
        .data()
        .unwrap_or_else(|_| expression.clone());
    let refused = || {
        format!(
            "a query on semantic view \"{}\" groups by its dimensions, or by date_trunc, EXTRACT(YEAR) or a cast of one; {shown} is not one",
            view.name
        )
    };
    let (dimension, key): (String, Key) = key(&expression, view).ok_or_else(refused)?;
    let grain: Option<&str> = match key {
        Key::Time { grain } => Some(grain),
        Key::Year => Some(YEAR_GRAIN),
        Key::Value => None,
    };
    let Some(grain) = grain else {
        return Ok((dimension, expression));
    };
    let target: String = format!("{METRIC_TIME}__{grain}");
    let same_type: bool = matches!(
        (view.field(&dimension), view.field(&target)),
        (Some(read), Some(bucket)) if read.data_type() == bucket.data_type()
    );
    if !same_type {
        return Err(refused());
    }
    let name: String = expression.schema_name().to_string();
    let rewritten: Expr = expression
        .transform(|node: Expr| swapped(node, &dimension, &target))
        .data()
        .map_err(|error| error.to_string())?;
    let named: Expr = rewritten.alias(name);
    Ok((target, named))
}

/// Why a metric was read some other way than through SUM, MIN or MAX.
pub(crate) fn only_aggregated(view: &str, metric: &str) -> String {
    format!(
        "metric \"{metric}\" of semantic view \"{view}\" can be read only through SUM, MIN or MAX, \
         grouped by the view's dimensions"
    )
}

/// The dimension `expression` reads and what it makes of it, when it keeps each value of its bucket apart; a cast to `double precision` written through text, as `sqlmetric_float_text` reads it, is a cast.
fn key(expression: &Expr, view: &ViewTable) -> Option<(String, Key)> {
    match expression {
        Expr::Column(column) if view.is_dimension(&column.name) => {
            let key: Key = match bucket_grain(&column.name) {
                Some(grain) => Key::Time { grain },
                None => Key::Value,
            };
            Some((column.name.clone(), key))
        }
        Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field }) => {
            let (dimension, key) = key(expr, view)?;
            let from: &DataType = view.field(&dimension)?.data_type();
            kept_apart(&key, from, field.data_type()).then_some((dimension, key))
        }
        Expr::ScalarFunction(call) if call.func.name() == FLOAT_TEXT => {
            let [argument] = call.args.as_slice() else {
                return None;
            };
            let (dimension, key) = key(argument, view)?;
            let from: &DataType = view.field(&dimension)?.data_type();
            kept_apart(&key, from, &DataType::Float64).then_some((dimension, key))
        }
        Expr::ScalarFunction(call) if call.func.name() == EXTRACT => match call.args.as_slice() {
            [part, _, _] => key(part, view),
            _ => None,
        },
        Expr::ScalarFunction(call) => {
            let [unit, argument] = call.args.as_slice() else {
                return None;
            };
            let unit: String = text_literal(unit)?.to_ascii_lowercase();
            let (dimension, Key::Time { grain }) = key(argument, view)? else {
                return None;
            };
            let name: &str = call.func.name();
            if name == DATE_TRUNC {
                truncated(grain, &unit).map(|grain| (dimension, Key::Time { grain }))
            } else if name == DATE_PART && unit == YEAR_GRAIN && nests(grain, YEAR_GRAIN) {
                Some((dimension, Key::Year))
            } else {
                None
            }
        }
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

/// Whether a cast from `from` to `to` keeps the values `key` describes apart: text to text; a bucket of metric time, which starts at midnight, to a date, a timestamp with or without a time zone, or text; a year to a number or text; and any value to its own type or text.
fn kept_apart(key: &Key, from: &DataType, to: &DataType) -> bool {
    let text: bool = matches!(
        to,
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
    );
    match key {
        Key::Time { .. } => {
            text || matches!(
                to,
                DataType::Date32 | DataType::Date64 | DataType::Timestamp(..)
            )
        }
        Key::Year => {
            text || matches!(
                to,
                DataType::Int32 | DataType::Int64 | DataType::Float64 | DataType::Decimal128(..)
            )
        }
        Key::Value => text || from == to,
    }
}

/// The text of a string literal.
fn text_literal(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Literal(value, _) => value.try_as_str().flatten(),
        _ => None,
    }
}

/// `node`, reading column `target` where it read `dimension`.
fn swapped(node: Expr, dimension: &str, target: &str) -> Result<Transformed<Expr>> {
    match node {
        Expr::Column(column) if column.name == dimension => Ok(Transformed::yes(Expr::Column(
            Column::new(column.relation, target),
        ))),
        other => Ok(Transformed::no(other)),
    }
}
