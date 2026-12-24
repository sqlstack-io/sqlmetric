//! `in_range`: whether a value lies within a `RANGE` frame offset of another, as PostgreSQL 17's `in_range` support functions of the integer types, `numeric`, the float types and the date and time types decide it.

use crate::constants::FLOAT_ZERO;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::floats::float;
use crate::eval::_helpers::numbers::range_offsets::{
    decimal, float_in_range, integer, invalid_size, numeric_in_range,
};
use crate::eval::_helpers::temporal::range_offsets::{temporal_in_range, time_in_range};
use crate::values::models::{Numeric, Session, Value};

/// Whether `value` is at most, when `less`, else at least, `base` minus `offset` when `sub`, else plus it, as `in_range` computes it for the integer types, `numeric`, the float types with a `double precision` offset, and the date and time types with an interval offset in `session`; a negative or NaN offset is refused with 22013, of a `time` its time part alone.
pub(crate) fn in_range(
    (value, base): (&Value, &Value),
    offset: &Value,
    (sub, less): (bool, bool),
    session: &Session,
) -> Result<bool, EngineError> {
    let refused = invalid_size;
    match (value, base, offset) {
        (Value::Time(value), Value::Time(base), Value::Interval(offset)) => {
            return match offset.micros < 0 {
                true => Err(refused()),
                false => Ok(time_in_range(*value, *base, offset.micros, (sub, less))),
            };
        }
        (_, _, Value::Interval(offset)) => {
            return temporal_in_range((value, base), offset, (sub, less), session);
        }
        (_, _, Value::Float8(offset)) => {
            if offset.is_nan() || *offset < FLOAT_ZERO {
                return Err(refused());
            }
            let (Some(value), Some(base)) = (float(value), float(base)) else {
                return Ok(false);
            };
            return Ok(float_in_range(value, base, *offset, (sub, less)));
        }
        _ => {}
    }
    if let (Some(value), Some(base), Some(offset)) =
        (integer(value), integer(base), integer(offset))
    {
        if offset < 0 {
            return Err(refused());
        }
        let sum: i128 = match sub {
            true => base - offset,
            false => base + offset,
        };
        return Ok(match less {
            true => value <= sum,
            false => value >= sum,
        });
    }
    let (Some(value), Some(base), Some(offset)) = (decimal(value), decimal(base), decimal(offset))
    else {
        return Ok(false);
    };
    let negative: bool = match &offset {
        Numeric::Finite { digits, .. } => digits.sign() == num_bigint::Sign::Minus,
        Numeric::NaN | Numeric::NegativeInfinity => true,
        Numeric::PositiveInfinity => false,
    };
    if negative {
        return Err(refused());
    }
    Ok(numeric_in_range(&value, &base, &offset, (sub, less)))
}
