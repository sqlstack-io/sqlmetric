//! A resolved operator or function call computed over its arguments' values, and the order PostgreSQL gives two values of one type.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::bind::models::Op;
use crate::constants::{INVALID_PARAMETER_VALUE, NUMERIC_VALUE_OUT_OF_RANGE};
use crate::errors::EngineError;
use crate::eval::_helpers::expressions::arrays::{array_call, array_order};
use crate::eval::_helpers::numbers::floats::{float, float_call, float_compare};
use crate::eval::_helpers::numbers::integers::{integer, integer_call};
use crate::eval::_helpers::numbers::numeric_arithmetic::{
    numeric_abs, numeric_add, numeric_ceil_floor, numeric_compare, numeric_divide, numeric_gcd_lcm,
    numeric_held, numeric_integer_divide, numeric_multiply, numeric_negate, numeric_remainder,
    numeric_round, numeric_sign, numeric_subtract, numeric_truncate,
};
use crate::eval::_helpers::strings::functions::string_function;
use crate::eval::_helpers::temporal::arithmetic::{interval_span, temporal_call, temporal_order};
use crate::eval::_helpers::temporal::functions::temporal_function;
use crate::values::models::{Numeric, PgType, Session, Value};

/// The most a `numeric` factorial takes before it overflows the type.
const LARGEST_FACTORIAL: i64 = 32_177;

/// How PostgreSQL orders two non-NULL values of the same kind: integers of any width by value, floats with NaN last, `numeric`s by value, `false` before `true`, a catalog type's by the bytes its send function writes, so a reg type's by its oid.
pub(crate) fn value_compare(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Numeric(left), Value::Numeric(right)) => numeric_compare(left, right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Text(left), Value::Text(right)) => left.cmp(right),
        (Value::Oid(left), Value::Oid(right)) => left.cmp(right),
        (Value::Char(left), Value::Char(right)) => left.cmp(right),
        (Value::Date(left), Value::Date(right)) => left.cmp(right),
        (Value::Time(left), Value::Time(right))
        | (Value::Timestamp(left), Value::Timestamp(right))
        | (Value::TimestampTz(left), Value::TimestampTz(right)) => left.cmp(right),
        (Value::Interval(left), Value::Interval(right)) => {
            interval_span(left).cmp(&interval_span(right))
        }
        (Value::Array(left), Value::Array(right)) => array_order(left, right),
        (Value::Catalog(left), Value::Catalog(right)) => left.binary.cmp(&right.binary),
        _ => match (integer(left), integer(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => float_compare(
                float(left).unwrap_or_default(),
                float(right).unwrap_or_default(),
            ),
        },
    }
}

/// How PostgreSQL orders two non-NULL values of `pg_type`: a `character`'s without its trailing spaces, as `bpcharcmp` does in the C collation; any other as `value_compare` orders it.
pub(crate) fn typed_compare(left: &Value, right: &Value, pg_type: PgType) -> Ordering {
    match (left, right, pg_type) {
        (Value::Text(left), Value::Text(right), PgType::Bpchar) => {
            left.trim_end_matches(' ').cmp(right.trim_end_matches(' '))
        }
        _ => value_compare(left, right),
    }
}

/// `op` over `args`, none of them NULL, answering a value of `result` in `session`.
pub(crate) fn computed(
    op: Op,
    args: &[Value],
    result: PgType,
    session: &Session,
) -> Result<Value, EngineError> {
    let ordered = |holds: fn(Ordering) -> bool| {
        let order: Ordering = temporal_order(&args[0], &args[1], session)
            .unwrap_or_else(|| value_compare(&args[0], &args[1]));
        Ok(Value::Bool(holds(order)))
    };
    if let Some(answer) = string_function(op, args, session) {
        return answer;
    }
    if let Some(answer) = array_call(op, args, session) {
        return answer;
    }
    match op {
        Op::Equal => ordered(Ordering::is_eq),
        Op::NotEqual => ordered(Ordering::is_ne),
        Op::Less => ordered(Ordering::is_lt),
        Op::LessEqual => ordered(Ordering::is_le),
        Op::Greater => ordered(Ordering::is_gt),
        Op::GreaterEqual => ordered(Ordering::is_ge),
        Op::Factorial => factorial(integer(&args[0]).unwrap_or_default()),
        Op::GenerateSeries | Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray => {
            Err(EngineError::new(
                crate::constants::INTERNAL_ERROR,
                "a set-returning function is computed only by the step reading its values",
            ))
        }
        Op::DateTrunc
        | Op::DatePart
        | Op::Extract
        | Op::Now
        | Op::CurrentDate
        | Op::LocalTimestamp
        | Op::LocalTime
        | Op::CurrentTime
        | Op::AtTimeZone
        | Op::StatementTimestamp
        | Op::ClockTimestamp
        | Op::Age
        | Op::JustifyHours
        | Op::JustifyDays
        | Op::JustifyInterval
        | Op::IsFinite
        | Op::MakeDate
        | Op::MakeTime
        | Op::MakeTimestamp
        | Op::MakeTimestampTz
        | Op::MakeInterval
        | Op::ToTimestamp
        | Op::ToChar
        | Op::ToDate
        | Op::ToTimestampText => temporal_function(op, args, session).unwrap_or_else(|| {
            Err(EngineError::new(
                crate::constants::INTERNAL_ERROR,
                "unsupported temporal call",
            ))
        }),
        _ if args.iter().any(temporal) => temporal_call(op, args, session).unwrap_or_else(|| {
            Err(EngineError::new(
                crate::constants::INTERNAL_ERROR,
                "unsupported temporal call",
            ))
        }),
        _ => match &args[0] {
            Value::Numeric(_) => numeric_call(op, args),
            Value::Float4(_) | Value::Float8(_) => {
                let floats: Vec<f64> = args
                    .iter()
                    .map(|arg| float(arg).unwrap_or_default())
                    .collect();
                float_call(op, &floats, result)
            }
            _ => {
                let integers: Vec<i64> = args
                    .iter()
                    .map(|arg| integer(arg).unwrap_or_default())
                    .collect();
                integer_call(op, &integers, result)
            }
        },
    }
}

/// Whether `value` is a date, time, timestamp or interval.
fn temporal(value: &Value) -> bool {
    matches!(
        value,
        Value::Date(_)
            | Value::Time(_)
            | Value::Timestamp(_)
            | Value::TimestampTz(_)
            | Value::Interval(_)
    )
}

/// `op` over `numeric` arguments, the second of `round` and `trunc` an `integer`.
fn numeric_call(op: Op, args: &[Value]) -> Result<Value, EngineError> {
    let number = |index: usize| match &args[index] {
        Value::Numeric(number) => number.clone(),
        _ => Numeric::NaN,
    };
    let places = || integer(&args[1]).unwrap_or_default();
    let left: Numeric = number(0);
    let answer: Numeric = match op {
        Op::Add => numeric_add(&left, &number(1)),
        Op::Subtract => numeric_subtract(&left, &number(1)),
        Op::Multiply => numeric_multiply(&left, &number(1)),
        Op::Divide => numeric_divide(&left, &number(1))?,
        Op::Remainder => numeric_remainder(&left, &number(1))?,
        Op::IntegerDivide => numeric_integer_divide(&left, &number(1))?,
        Op::Negate => numeric_negate(&left),
        Op::Abs => numeric_abs(&left),
        Op::Sign => numeric_sign(&left),
        Op::Round => numeric_round(&left, 0),
        Op::RoundTo => numeric_round(&left, places()),
        Op::Truncate => numeric_truncate(&left, 0),
        Op::TruncateTo => numeric_truncate(&left, places()),
        Op::Ceil => numeric_ceil_floor(&left, true),
        Op::Floor => numeric_ceil_floor(&left, false),
        Op::Gcd => numeric_gcd_lcm(&left, &number(1), true),
        Op::Lcm => numeric_gcd_lcm(&left, &number(1), false),
        _ => left,
    };
    numeric_held(answer).map(Value::Numeric)
}

/// `factorial(n)` as a `numeric`: 1 up to 1, refused with 22023 for a negative `n` and with 22003 past `LARGEST_FACTORIAL`.
fn factorial(n: i64) -> Result<Value, EngineError> {
    if n < 0 {
        return Err(EngineError::new(
            INVALID_PARAMETER_VALUE,
            "factorial of a negative number is undefined",
        ));
    }
    if n > LARGEST_FACTORIAL {
        return Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "value overflows numeric format",
        ));
    }
    let product: BigInt = (2..=n.max(1)).fold(BigInt::from(1), |product, factor| product * factor);
    Ok(Value::Numeric(Numeric::Finite {
        digits: product,
        scale: 0,
    }))
}
