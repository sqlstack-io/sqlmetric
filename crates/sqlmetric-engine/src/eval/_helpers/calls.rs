//! A resolved operator or function call computed over its arguments' values, and the order PostgreSQL gives two values of one type.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::bind::models::Op;
use crate::constants::{INVALID_PARAMETER_VALUE, NUMERIC_VALUE_OUT_OF_RANGE};
use crate::errors::EngineError;
use crate::eval::_helpers::floats::{float, float_call, float_compare};
use crate::eval::_helpers::integers::{integer, integer_call};
use crate::eval::_helpers::numeric_arithmetic::{
    numeric_abs, numeric_add, numeric_ceil_floor, numeric_compare, numeric_divide, numeric_gcd_lcm,
    numeric_held, numeric_integer_divide, numeric_multiply, numeric_negate, numeric_remainder,
    numeric_round, numeric_sign, numeric_subtract, numeric_truncate,
};
use crate::values::models::{Numeric, PgType, Value};

/// The most a `numeric` factorial takes before it overflows the type.
const LARGEST_FACTORIAL: i64 = 32_177;

/// How PostgreSQL orders two non-NULL values of the same kind: integers of any width by value, floats with NaN last, `numeric`s by value, `false` before `true`.
pub(crate) fn value_compare(left: &Value, right: &Value) -> Ordering {
    match (left, right) {
        (Value::Numeric(left), Value::Numeric(right)) => numeric_compare(left, right),
        (Value::Bool(left), Value::Bool(right)) => left.cmp(right),
        (Value::Text(left), Value::Text(right)) => left.cmp(right),
        _ => match (integer(left), integer(right)) {
            (Some(left), Some(right)) => left.cmp(&right),
            _ => float_compare(
                float(left).unwrap_or_default(),
                float(right).unwrap_or_default(),
            ),
        },
    }
}

/// `op` over `args`, none of them NULL, answering a value of `result`.
pub(crate) fn computed(op: Op, args: &[Value], result: PgType) -> Result<Value, EngineError> {
    let ordered =
        |holds: fn(Ordering) -> bool| Ok(Value::Bool(holds(value_compare(&args[0], &args[1]))));
    match op {
        Op::Equal => ordered(Ordering::is_eq),
        Op::NotEqual => ordered(Ordering::is_ne),
        Op::Less => ordered(Ordering::is_lt),
        Op::LessEqual => ordered(Ordering::is_le),
        Op::Greater => ordered(Ordering::is_gt),
        Op::GreaterEqual => ordered(Ordering::is_ge),
        Op::Factorial => factorial(integer(&args[0]).unwrap_or_default()),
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
