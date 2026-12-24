//! The parts of `in_range` past its offset checks: the values it reads as integers or `numeric`, and `in_range_numeric_numeric`'s comparison of a value with a base moved by an offset.

use std::cmp::Ordering;

use crate::constants::INVALID_PRECEDING_OR_FOLLOWING_SIZE;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::numeric_arithmetic::{
    numeric_add, numeric_compare, numeric_subtract,
};
use crate::eval::_helpers::numbers::numeric_conversions::numeric_from_integer;
use crate::values::models::{Numeric, Value};

/// The 22013 every `in_range` function refuses a negative or NaN offset with.
pub(crate) fn invalid_size() -> EngineError {
    EngineError::new(
        INVALID_PRECEDING_OR_FOLLOWING_SIZE,
        "invalid preceding or following size in window function",
    )
}

/// `in_range_numeric_numeric` past its offset check: NaN after every other value, an infinite offset or value deciding without arithmetic.
pub(crate) fn numeric_in_range(
    value: &Numeric,
    base: &Numeric,
    offset: &Numeric,
    (sub, less): (bool, bool),
) -> bool {
    match (value, base, offset) {
        (Numeric::NaN, Numeric::NaN, _) => true,
        (Numeric::NaN, _, _) => !less,
        (_, Numeric::NaN, _) => less,
        (_, _, Numeric::PositiveInfinity) => {
            let undefined: bool = match sub {
                true => *base == Numeric::PositiveInfinity,
                false => *base == Numeric::NegativeInfinity,
            };
            match (undefined, sub, less) {
                (true, ..) => true,
                (false, true, true) => *value == Numeric::NegativeInfinity,
                (false, true, false) | (false, false, true) => true,
                (false, false, false) => *value == Numeric::PositiveInfinity,
            }
        }
        (Numeric::PositiveInfinity, _, _) => *base == Numeric::PositiveInfinity || !less,
        (Numeric::NegativeInfinity, _, _) => *base == Numeric::NegativeInfinity || less,
        (_, Numeric::NegativeInfinity, _) => !less,
        (_, Numeric::PositiveInfinity, _) => less,
        _ => {
            let sum: Numeric = match sub {
                true => numeric_subtract(base, offset),
                false => numeric_add(base, offset),
            };
            match less {
                true => numeric_compare(value, &sum) != Ordering::Greater,
                false => numeric_compare(value, &sum) != Ordering::Less,
            }
        }
    }
}

/// An integer value, widened.
pub(crate) fn integer(value: &Value) -> Option<i128> {
    match value {
        Value::Int2(value) => Some(i128::from(*value)),
        Value::Int4(value) => Some(i128::from(*value)),
        Value::Int8(value) => Some(i128::from(*value)),
        _ => None,
    }
}

/// A `numeric` value, an integer read as one.
pub(crate) fn decimal(value: &Value) -> Option<Numeric> {
    match value {
        Value::Numeric(value) => Some(value.clone()),
        Value::Int2(value) => Some(numeric_from_integer(i64::from(*value))),
        Value::Int4(value) => Some(numeric_from_integer(i64::from(*value))),
        Value::Int8(value) => Some(numeric_from_integer(*value)),
        _ => None,
    }
}

/// `in_range_float8_float8`, and `in_range_float4_float8` over widened values, past its offset check: NaN after every other value, and a base an infinite offset moves past its own infinity holding every value.
pub(crate) fn float_in_range(
    value: f64,
    base: f64,
    offset: f64,
    (sub, less): (bool, bool),
) -> bool {
    if value.is_nan() {
        return base.is_nan() || !less;
    }
    if base.is_nan() {
        return less;
    }
    let past_infinity: bool = match sub {
        true => base == f64::INFINITY,
        false => base == f64::NEG_INFINITY,
    };
    if offset.is_infinite() && past_infinity {
        return true;
    }
    let sum: f64 = match sub {
        true => base - offset,
        false => base + offset,
    };
    match less {
        true => value <= sum,
        false => value >= sum,
    }
}
