//! Aggregate functions in DuckDB SQL, and the type a median or interpolated percentile keeps.

use crate::ir::models::{Column, SemanticModel};
use crate::ir::types::Aggregation;
use crate::planner::models::ValueType;

/// The most significant digits a DOUBLE interpolation of a decimal returns exactly.
const MAX_EXACT_DIGITS: u8 = 15;

/// DuckDB's width and scale of a `DECIMAL` written without them.
const DEFAULT_DECIMAL: (u8, u8) = (18, 3);

/// How many decimal digits `fraction` is written with, such as 1 for `0.5` and 2 for `0.25`.
fn fraction_digits(fraction: f64) -> u8 {
    let written: String = fraction.to_string();
    written.split_once('.').map_or(0, |(_, digits)| {
        u8::try_from(digits.len()).unwrap_or(u8::MAX)
    })
}

/// `PERCENTILE_CONT(fraction)` of `value`; for a decimal of at most 15 digits with `fraction`'s, cast exactly at its scale plus those digits, then rounded half away from zero.
fn interpolated(fraction: f64, value: &str, value_type: ValueType) -> String {
    let ValueType::Decimal { width, scale } = value_type else {
        return format!("PERCENTILE_CONT({fraction}) WITHIN GROUP (ORDER BY {value})");
    };
    let digits: u8 = fraction_digits(fraction);
    let (exact_width, exact_scale) = (width + digits, scale + digits);
    format!(
        "CAST(ROUND(CAST(PERCENTILE_CONT({fraction}) WITHIN GROUP (ORDER BY CAST({value} AS DOUBLE)) \
         AS DECIMAL({exact_width}, {exact_scale})), {scale}) AS DECIMAL({width}, {scale}))"
    )
}

/// `agg` applied to `value`, whose type is `value_type`, in DuckDB SQL.
pub(crate) fn aggregate_sql(agg: Aggregation, value: &str, value_type: ValueType) -> String {
    match agg {
        Aggregation::Sum => format!("SUM({value})"),
        Aggregation::SumBoolean => format!("SUM(CASE WHEN {value} THEN 1 ELSE 0 END)"),
        Aggregation::Count => format!("SUM(CASE WHEN {value} IS NOT NULL THEN 1 ELSE 0 END)"),
        Aggregation::CountDistinct => format!("COUNT(DISTINCT {value})"),
        Aggregation::Min => format!("MIN({value})"),
        Aggregation::Max => format!("MAX({value})"),
        Aggregation::Average => format!("AVG({value})"),
        Aggregation::Median => interpolated(0.5, value, value_type),
        Aggregation::Percentile {
            percentile,
            discrete,
            approximate,
        } => match (approximate, discrete) {
            (true, _) => format!("APPROX_QUANTILE({value}, {percentile})"),
            (false, true) => {
                format!("PERCENTILE_DISC({percentile}) WITHIN GROUP (ORDER BY {value})")
            }
            (false, false) => interpolated(percentile, value, value_type),
        },
    }
}

/// `DECIMAL(w, s)`'s width and scale, `None` for any other type, or why its arguments are unreadable.
fn decimal(data_type: &str) -> Result<Option<(u8, u8)>, String> {
    let compact: String = data_type
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect::<String>()
        .to_ascii_uppercase();
    let Some(arguments) = ["DECIMAL", "NUMERIC"]
        .iter()
        .find_map(|name| compact.strip_prefix(name))
    else {
        return Ok(None);
    };
    if arguments.is_empty() {
        return Ok(Some(DEFAULT_DECIMAL));
    }
    let unreadable = || format!("type \"{data_type}\" has unreadable precision and scale");
    let inner: &str = arguments
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        .ok_or_else(unreadable)?;
    let (width, scale) = inner.split_once(',').unwrap_or((inner, "0"));
    match (width.parse::<u8>(), scale.parse::<u8>()) {
        (Ok(width), Ok(scale)) => Ok(Some((width, scale))),
        _ => Err(unreadable()),
    }
}

/// The column `expr` names, unquoted, when it is a bare column name rather than an expression.
fn column_name(expr: &str) -> Option<&str> {
    let name: &str = expr.trim();
    let name: &str = name
        .strip_prefix('"')
        .and_then(|quoted| quoted.strip_suffix('"'))
        .unwrap_or(name);
    (!name.is_empty()
        && name
            .chars()
            .all(|character| character.is_alphanumeric() || character == '_'))
    .then_some(name)
}

/// The type `model` declares for column `name`, if it declares one.
fn column_type<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model str> {
    model
        .columns
        .as_deref()?
        .iter()
        .find(|column: &&Column| column.name.eq_ignore_ascii_case(name))?
        .data_type
        .as_deref()
}

/// The fraction `agg` takes the value at, when it interpolates between two values.
fn interpolated_fraction(agg: Aggregation) -> Option<f64> {
    match agg {
        Aggregation::Median => Some(0.5),
        Aggregation::Percentile {
            percentile,
            discrete: false,
            approximate: false,
        } => Some(percentile),
        _ => None,
    }
}

/// The type `agg` of `expr` interpolates between, or why it cannot keep it; `Other` when `agg` does not interpolate.
pub(crate) fn interpolated_type(
    model: &SemanticModel,
    (agg, expr): (Aggregation, &str),
) -> Result<ValueType, String> {
    let Some(fraction) = interpolated_fraction(agg) else {
        return Ok(ValueType::Other);
    };
    let Some(column) = column_name(expr) else {
        return Err(format!(
            "a median or interpolated percentile keeps its value's type only over a column, and \
             \"{expr}\" is an expression; make the measure a column of model \"{}\"",
            model.name
        ));
    };
    let Some(data_type) = column_type(model, column) else {
        return Err(format!(
            "a median or interpolated percentile of \"{column}\" needs the column's type, which \
             model \"{}\" does not declare; declare it in the model's columns, run `sqlmetric \
             query` against a target that holds {}, or compile from a SQLBuild project, whose \
             semantic.json declares column types",
            model.name, model.relation
        ));
    };
    let Some((width, scale)) = decimal(data_type)? else {
        return Ok(ValueType::Other);
    };
    let digits: u8 = width.saturating_add(fraction_digits(fraction));
    if digits > MAX_EXACT_DIGITS {
        return Err(format!(
            "a median or interpolated percentile of \"{column}\" ({data_type}) at {fraction} needs \
             {digits} significant digits, and is exact only up to {MAX_EXACT_DIGITS}: the width \
             plus the fraction's decimal digits"
        ));
    }
    Ok(ValueType::Decimal { width, scale })
}
