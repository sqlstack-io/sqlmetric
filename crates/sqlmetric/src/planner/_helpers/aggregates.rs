//! Aggregate functions in DuckDB SQL, and the type a median or interpolated percentile keeps.

use crate::ir::models::{Column, SemanticModel};
use crate::ir::types::Aggregation;
use crate::planner::_helpers::rows::quoted;
use crate::planner::models::ValueType;

/// The largest scale a decimal holds.
const MAX_SCALE: u8 = 38;

/// The most decimal digits of a fraction whose whole-number weights and ranks fit a decimal.
const MAX_FRACTION_DIGITS: u8 = 19;

/// The column holding a row's place among its group's values, from 1.
const RANK: &str = "__rank";

/// The column holding how many values a row's group has.
const COUNT: &str = "__count";

/// The column holding a row's weighted value, truncated at the value's scale.
const WHOLE: &str = "__whole";

/// The column holding the rest of a row's weighted value, below its scale.
const PART: &str = "__part";

/// DuckDB's width and scale of a `DECIMAL` written without them.
const DEFAULT_DECIMAL: (u8, u8) = (18, 3);

/// `fraction` as a whole numerator over ten to the power of its decimal digits, such as `(9, 1)` for `0.9`.
fn fraction_parts(fraction: f64) -> (u128, u8) {
    let written: String = fraction.to_string();
    let (whole, digits) = written.split_once('.').unwrap_or((&written, ""));
    (
        format!("{whole}{digits}").parse::<u128>().unwrap_or(0),
        u8::try_from(digits.len()).unwrap_or(u8::MAX),
    )
}

/// One unit of the last of `scale` decimal digits, as a decimal literal, such as `0.01` for 2.
fn unit(scale: u8) -> String {
    let digits: usize = usize::from(scale);
    let written: String = match digits {
        0 => "1".to_owned(),
        _ => format!("0.{}1", "0".repeat(digits - 1)),
    };
    format!("CAST({written} AS DECIMAL({}, {scale}))", scale.max(1))
}

/// `PERCENTILE_CONT(fraction)` of `value`; for a decimal, the exact interpolation of the rows `ranked_source` weights, rounded half away from zero at its scale.
fn interpolated(fraction: f64, value: &str, value_type: ValueType) -> String {
    let ValueType::Decimal { width, scale } = value_type else {
        return format!("PERCENTILE_CONT({fraction}) WITHIN GROUP (ORDER BY {value})");
    };
    let (whole, part) = (
        format!("SUM(r.{})", quoted(WHOLE)),
        format!("SUM(r.{})", quoted(PART)),
    );
    let total: String = format!("{whole} + ROUND({part}, {scale})");
    let rest: String = format!("({part} - ROUND({part}, {scale}))");
    let unit: String = unit(scale);
    format!(
        "CAST({total} + CASE WHEN ABS({rest}) * 2 = {unit} THEN CASE WHEN {rest} > 0 AND {total} >= 0 \
         THEN {unit} WHEN {rest} < 0 AND {total} <= 0 THEN -{unit} ELSE 0 END ELSE 0 END \
         AS DECIMAL({width}, {scale}))"
    )
}

/// `source`, read as alias `r`, with each row ranked by `value` within its group of `partition` and weighted for `agg`'s exact interpolation when `value_type` is a decimal; otherwise `source` itself.
pub(crate) fn ranked_source(
    source: &str,
    (value, partition): (&str, &[String]),
    (agg, value_type): (Aggregation, ValueType),
) -> String {
    let (Some(fraction), ValueType::Decimal { scale, .. }) =
        (interpolated_fraction(agg), value_type)
    else {
        return source.to_owned();
    };
    let (numerator, digits) = fraction_parts(fraction);
    let denominator: String = format!("1{}", "0".repeat(usize::from(digits)));
    let window: String = match partition {
        [] => String::new(),
        _ => format!("PARTITION BY {}", partition.join(", ")),
    };
    let (rank, count) = (
        format!("CAST(r.{} AS DECIMAL(38, 0))", quoted(RANK)),
        format!("CAST(r.{} AS DECIMAL(38, 0))", quoted(COUNT)),
    );
    let position: String = format!("({count} - 1) * {numerator}");
    let below: String = format!("({rank} - 1) * {denominator}");
    let above: String = format!("({rank} - 2) * {denominator}");
    let weight: String = format!(
        "CASE WHEN {below} <= {position} AND {position} < {rank} * {denominator} \
         THEN {denominator} - ({position} - {below}) \
         WHEN {above} <= {position} AND {position} < {below} THEN {position} - {above} ELSE 0 END"
    );
    let shifted: String = format!("{value} * {}", unit(digits));
    let truncated: String = format!("TRUNC({shifted}, {scale})");
    format!(
        "(SELECT r.*, {truncated} * ({weight}) AS {}, ({shifted} - {truncated}) * ({weight}) AS {}\n\
         FROM (SELECT r.*, ROW_NUMBER() OVER ({window} ORDER BY {value} NULLS LAST) AS {}, \
         COUNT({value}) OVER ({window}) AS {}\nFROM {source}) AS r) AS r",
        quoted(WHOLE),
        quoted(PART),
        quoted(RANK),
        quoted(COUNT)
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
    let digits: u8 = fraction_parts(fraction).1;
    if digits > MAX_FRACTION_DIGITS {
        return Err(format!(
            "a median or interpolated percentile of \"{column}\" ({data_type}) at {fraction} has \
             {digits} decimal digits, and its exact interpolation takes at most \
             {MAX_FRACTION_DIGITS}; round the percentile"
        ));
    }
    let needed: u8 = scale.saturating_add(digits);
    if needed > MAX_SCALE {
        return Err(format!(
            "a median or interpolated percentile of \"{column}\" ({data_type}) at {fraction} needs \
             scale {needed}, and a decimal holds at most {MAX_SCALE}: the column's scale plus the \
             fraction's decimal digits"
        ));
    }
    Ok(ValueType::Decimal { width, scale })
}
