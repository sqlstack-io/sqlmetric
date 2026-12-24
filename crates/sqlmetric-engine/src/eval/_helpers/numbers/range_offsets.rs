//! The parts of `in_range` past its offset checks: the values it reads as integers or `numeric`, and `in_range_numeric_numeric`'s comparison of a value with a base moved by an offset.

use std::cmp::Ordering;

use crate::eval::_helpers::numbers::numeric_arithmetic::{
    numeric_add, numeric_compare, numeric_subtract,
};
use crate::eval::_helpers::numbers::numeric_conversions::numeric_from_integer;
use crate::values::models::{Numeric, Value};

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
