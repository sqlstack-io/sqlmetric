//! PostgreSQL 17's float operators and functions over `real` and `double precision`, with the overflow, underflow and domain errors its `float.c` raises.

use crate::constants::{
    DIVISION_BY_ZERO, FLOAT_ONE, FLOAT_ZERO, INVALID_ARGUMENT_FOR_LOG, INVALID_ARGUMENT_FOR_POWER,
    NUMERIC_VALUE_OUT_OF_RANGE,
};
use crate::eval::_helpers::numbers::cube_root::cube_root;
use std::cmp::Ordering;
use std::num::FpCategory;

use crate::bind::models::Op;
use crate::errors::EngineError;
use crate::values::models::{PgType, Value};

/// A float value as an `f64`, none for any other value.
pub(crate) fn float(value: &Value) -> Option<f64> {
    match value {
        Value::Float4(value) => Some(f64::from(*value)),
        Value::Float8(value) => Some(*value),
        _ => None,
    }
}

/// Whether `value` is zero, of either sign.
fn is_zero(value: f64) -> bool {
    value.classify() == FpCategory::Zero
}

/// PostgreSQL's float overflow.
pub(crate) fn overflow() -> EngineError {
    EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "value out of range: overflow")
}

/// PostgreSQL's float underflow.
pub(crate) fn underflow() -> EngineError {
    EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "value out of range: underflow")
}

/// `number` narrowed to a `real` as PostgreSQL's `float84` narrows it: refused with 22003 when a finite value overflows or a nonzero one underflows.
pub(crate) fn narrowed(number: f64) -> Result<f32, EngineError> {
    let narrowed: f32 = number as f32;
    match () {
        () if narrowed.is_infinite() && !number.is_infinite() => Err(overflow()),
        () if f64::from(narrowed) == FLOAT_ZERO && number != FLOAT_ZERO => Err(underflow()),
        () => Ok(narrowed),
    }
}

/// How PostgreSQL orders two floats: NaN equal to itself and after every other value, -0 equal to 0.
pub(crate) fn float_compare(left: f64, right: f64) -> Ordering {
    match (left.is_nan(), right.is_nan()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => left.partial_cmp(&right).unwrap_or(Ordering::Equal),
    }
}

/// `op` over the floats `args`, answering a float of `result`: a `real` computed in single precision.
pub(crate) fn float_call(op: Op, args: &[f64], result: PgType) -> Result<Value, EngineError> {
    match result {
        PgType::Float4 => {
            let single: Vec<f64> = args.iter().map(|value| f64::from(*value as f32)).collect();
            let answer: f64 = float_answer(op, &single, |value| f64::from(value as f32))?;
            Ok(Value::Float4(answer as f32))
        }
        _ => float_answer(op, args, |value| value).map(Value::Float8),
    }
}

/// `op` over `args`, each result rounded to the type's precision by `width`, with PostgreSQL's errors.
fn float_answer(op: Op, args: &[f64], width: fn(f64) -> f64) -> Result<f64, EngineError> {
    let left: f64 = args[0];
    let right: f64 = args.get(1).copied().unwrap_or_default();
    let finite_inputs: bool = args.iter().all(|value| !value.is_infinite());
    let checked = |answer: f64, underflows: bool| -> Result<f64, EngineError> {
        let answer: f64 = width(answer);
        match () {
            () if answer.is_infinite() && finite_inputs => Err(overflow()),
            () if is_zero(answer) && underflows => Err(underflow()),
            () => Ok(answer),
        }
    };
    match op {
        Op::Add => checked(left + right, false),
        Op::Subtract => checked(left - right, false),
        Op::Multiply => checked(left * right, !is_zero(left) && !is_zero(right)),
        Op::Divide if is_zero(right) && !left.is_nan() => {
            Err(EngineError::new(DIVISION_BY_ZERO, "division by zero"))
        }
        Op::Divide => {
            let answer: f64 = width(left / right);
            match () {
                () if answer.is_infinite() && !left.is_infinite() => Err(overflow()),
                () if is_zero(answer) && !is_zero(left) && !right.is_infinite() => Err(underflow()),
                () => Ok(answer),
            }
        }
        Op::Negate => Ok(-left),
        Op::Identity => Ok(left),
        Op::Abs => Ok(left.abs()),
        Op::Sign => Ok(match float_compare(left, 0.0) {
            _ if left.is_nan() => 0.0,
            Ordering::Greater => 1.0,
            Ordering::Less => -1.0,
            Ordering::Equal => 0.0,
        }),
        Op::Round => Ok(left.round_ties_even()),
        Op::Truncate => Ok(left.trunc()),
        Op::Ceil => Ok(left.ceil()),
        Op::Floor => Ok(left.floor()),
        Op::Power => power(left, right),
        Op::Sqrt if left < FLOAT_ZERO => Err(EngineError::new(
            INVALID_ARGUMENT_FOR_POWER,
            "cannot take square root of a negative number",
        )),
        Op::Sqrt => Ok(left.sqrt()),
        Op::Cbrt => Ok(cube_root(left)),
        Op::Exp => {
            let answer: f64 = left.exp();
            match () {
                () if answer.is_infinite() && left.is_finite() => Err(overflow()),
                () if is_zero(answer) && left.is_finite() => Err(underflow()),
                () => Ok(answer),
            }
        }
        Op::Ln | Op::Log10 => {
            if is_zero(left) {
                return Err(EngineError::new(
                    INVALID_ARGUMENT_FOR_LOG,
                    "cannot take logarithm of zero",
                ));
            }
            if left < FLOAT_ZERO {
                return Err(EngineError::new(
                    INVALID_ARGUMENT_FOR_LOG,
                    "cannot take logarithm of a negative number",
                ));
            }
            let answer: f64 = match op {
                Op::Ln => left.ln(),
                _ => left.log10(),
            };
            match () {
                () if answer.is_infinite() && !left.is_infinite() => Err(overflow()),
                () if is_zero(answer) && left != FLOAT_ONE => Err(underflow()),
                () => Ok(answer),
            }
        }
        _ => Ok(left),
    }
}

/// `base ^ exponent` as PostgreSQL's `dpow` answers it: refused with 2201F for zero to a negative power or a negative number to a fractional one, and with 22003 when a finite power overflows or underflows.
fn power(base: f64, exponent: f64) -> Result<f64, EngineError> {
    if is_zero(base) && exponent < FLOAT_ZERO {
        return Err(EngineError::new(
            INVALID_ARGUMENT_FOR_POWER,
            "zero raised to a negative power is undefined",
        ));
    }
    if base < FLOAT_ZERO && exponent.is_finite() && exponent.floor() != exponent {
        return Err(EngineError::new(
            INVALID_ARGUMENT_FOR_POWER,
            "a negative number raised to a non-integer power yields a complex result",
        ));
    }
    let answer: f64 = base.powf(exponent);
    let finite: bool = base.is_finite() && exponent.is_finite();
    match () {
        () if finite && answer.is_infinite() => Err(overflow()),
        () if finite && is_zero(answer) && !is_zero(base) => Err(underflow()),
        () => Ok(answer),
    }
}
