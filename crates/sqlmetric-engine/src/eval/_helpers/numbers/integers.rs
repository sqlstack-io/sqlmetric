//! PostgreSQL 17's integer operators and functions over `smallint`, `integer` and `bigint`, mixed widths included, with its overflow and division errors.

use crate::bind::models::Op;
use crate::constants::{DIVISION_BY_ZERO, NUMERIC_VALUE_OUT_OF_RANGE};
use crate::errors::EngineError;
use crate::values::models::{PgType, Value};

/// An integer value as an `i64`, none for any other value.
pub(crate) fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Int2(value) => Some(i64::from(*value)),
        Value::Int4(value) => Some(i64::from(*value)),
        Value::Int8(value) => Some(*value),
        _ => None,
    }
}

/// `value` as an integer of `pg_type`, refused with PostgreSQL's 22003 naming the type when it does not fit.
pub(crate) fn integer_of(value: i128, pg_type: PgType) -> Result<Value, EngineError> {
    let out_of_range =
        |name: &str| EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, format!("{name} out of range"));
    match pg_type {
        PgType::Int2 => i16::try_from(value)
            .map(Value::Int2)
            .map_err(|_| out_of_range("smallint")),
        PgType::Int4 => i32::try_from(value)
            .map(Value::Int4)
            .map_err(|_| out_of_range("integer")),
        _ => i64::try_from(value)
            .map(Value::Int8)
            .map_err(|_| out_of_range("bigint")),
    }
}

/// `op` over the integers `args`, answering an integer of `result`.
pub(crate) fn integer_call(op: Op, args: &[i64], result: PgType) -> Result<Value, EngineError> {
    let left: i128 = i128::from(args[0]);
    let right: i128 = args.get(1).copied().map_or(0, i128::from);
    let zero = || EngineError::new(DIVISION_BY_ZERO, "division by zero");
    let shift: u32 = u32::from_ne_bytes(i32::try_from(right).unwrap_or_default().to_ne_bytes());
    let answer: i128 = match op {
        Op::Add => left + right,
        Op::Subtract => left - right,
        Op::Multiply => left * right,
        Op::Divide if right == 0 => return Err(zero()),
        Op::Divide => left / right,
        Op::Remainder if right == 0 => return Err(zero()),
        Op::Remainder => left % right,
        Op::Negate => -left,
        Op::Abs => left.abs(),
        Op::BitAnd => left & right,
        Op::BitOr => left | right,
        Op::BitXor => left ^ right,
        Op::BitNot => !left,
        Op::ShiftLeft | Op::ShiftRight => shifted(op, args[0], shift, result),
        Op::Gcd => gcd(left, right),
        Op::Lcm => match gcd(left, right) {
            0 => 0,
            divisor => (left / divisor * right).abs(),
        },
        _ => left,
    };
    integer_of(answer, result)
}

/// `value << shift` or `value >> shift` as C shifts an integer of `width`: a `smallint` shifted as an `int` and cut back to 16 bits, the shift taken modulo the width shifted in.
fn shifted(op: Op, value: i64, shift: u32, width: PgType) -> i128 {
    let left: bool = op == Op::ShiftLeft;
    let narrow = |value: i32| match left {
        true => value.wrapping_shl(shift),
        false => value.wrapping_shr(shift),
    };
    match width {
        PgType::Int2 => i128::from(narrow(i32::try_from(value).unwrap_or_default()) as i16),
        PgType::Int4 => i128::from(narrow(i32::try_from(value).unwrap_or_default())),
        _ => i128::from(match left {
            true => value.wrapping_shl(shift),
            false => value.wrapping_shr(shift),
        }),
    }
}

/// The greatest common divisor of two integers, never negative.
fn gcd(left: i128, right: i128) -> i128 {
    let (mut a, mut b): (i128, i128) = (left.abs(), right.abs());
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}
