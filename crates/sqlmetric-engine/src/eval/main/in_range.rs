//! `in_range`: whether a value lies within a `RANGE` frame offset of another, as PostgreSQL 17's `in_range` support functions of the integer types and `numeric` decide it.

use crate::constants::INVALID_PRECEDING_OR_FOLLOWING_SIZE;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::range_offsets::{decimal, integer, numeric_in_range};
use crate::values::models::{Numeric, Value};

/// Whether `value` is at most, when `less`, else at least, `base` minus `offset` when `sub`, else plus it, as `in_range` computes it for the integer types and `numeric`; a negative or NaN offset is refused with 22013.
pub(crate) fn in_range(
    value: &Value,
    base: &Value,
    offset: &Value,
    (sub, less): (bool, bool),
) -> Result<bool, EngineError> {
    let refused = || {
        EngineError::new(
            INVALID_PRECEDING_OR_FOLLOWING_SIZE,
            "invalid preceding or following size in window function",
        )
    };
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
