//! The values of `generate_series` as PostgreSQL 17's `generate_series_step_int4`, `_int8`, `_numeric` and `generate_series_timestamp[tz]` compute them: each step's checks made before the first value, then values from the start while they have not passed the stop.

use std::cmp::Ordering;

use crate::bind::models::Op;
use crate::constants::INVALID_PARAMETER_VALUE;
use crate::errors::EngineError;
use crate::eval::_helpers::expressions::calls::{computed, value_compare};
use crate::eval::_helpers::numbers::numeric_arithmetic::numeric_add;
use crate::eval::_helpers::temporal::arithmetic::interval_span;
use crate::values::models::{Interval, Numeric, PgType, Session, Value};

/// A refusal of a series' argument with 22023.
fn refused(message: &str) -> EngineError {
    EngineError::new(INVALID_PARAMETER_VALUE, message)
}

/// Whether `interval` is `infinity` or `-infinity`.
fn infinite(interval: &Interval) -> bool {
    let all = |months: i32, days: i32, micros: i64| {
        interval.months == months && interval.days == days && interval.micros == micros
    };
    all(i32::MAX, i32::MAX, i64::MAX) || all(i32::MIN, i32::MIN, i64::MIN)
}

/// The numeric checks `generate_series_step_numeric` makes before its first value.
fn checked_numerics(start: &Numeric, stop: &Numeric, step: &Numeric) -> Result<(), EngineError> {
    for (value, what) in [
        (start, "start value"),
        (stop, "stop value"),
        (step, "step size"),
    ] {
        match value {
            Numeric::NaN => return Err(refused(&format!("{what} cannot be NaN"))),
            Numeric::PositiveInfinity | Numeric::NegativeInfinity => {
                return Err(refused(&format!("{what} cannot be infinity")));
            }
            Numeric::Finite { .. } => {}
        }
    }
    Ok(())
}

/// The sign of `step`, a series' step, after the checks its function makes: an integer, `numeric` or `interval` step of zero refused with 22023, and an infinite `interval` too.
fn step_sign(args: &[Value], step: &Value) -> Result<Ordering, EngineError> {
    let sign: Ordering = match step {
        Value::Numeric(step) => {
            if let (Value::Numeric(start), Value::Numeric(stop)) = (&args[0], &args[1]) {
                checked_numerics(start, stop, step)?;
            }
            match step {
                Numeric::Finite { digits, .. } => digits.sign().cmp(&num_bigint::Sign::NoSign),
                _ => Ordering::Equal,
            }
        }
        Value::Interval(step) => {
            if !infinite(step) && interval_span(step) == 0 {
                return Err(refused("step size cannot equal zero"));
            }
            if infinite(step) {
                return Err(refused("step size cannot be infinite"));
            }
            interval_span(step).cmp(&0)
        }
        Value::Int4(step) => step.cmp(&0),
        Value::Int8(step) => step.cmp(&0),
        _ => Ordering::Equal,
    };
    match sign {
        Ordering::Equal => Err(refused("step size cannot equal zero")),
        sign => Ok(sign),
    }
}

/// The value after `current` by `step`, of `result`: none once an integer overflows its type, where PostgreSQL's series ends.
fn next(
    current: &Value,
    step: &Value,
    (result, session): (PgType, &Session),
) -> Result<Option<Value>, EngineError> {
    Ok(match (current, step) {
        (Value::Int4(current), Value::Int4(step)) => current.checked_add(*step).map(Value::Int4),
        (Value::Int8(current), Value::Int8(step)) => current.checked_add(*step).map(Value::Int8),
        (Value::Numeric(current), Value::Numeric(step)) => {
            Some(Value::Numeric(numeric_add(current, step)))
        }
        _ => Some(computed(
            Op::Add,
            &[current.clone(), step.clone()],
            result,
            session,
        )?),
    })
}

/// The values of `generate_series(args)` answering `result` in `session`, none when an argument is NULL, as its strict functions answer; more than `limit` values make it answer none.
pub(crate) fn series(
    args: &[Value],
    (result, session): (PgType, &Session),
    limit: usize,
) -> Result<Option<Vec<Value>>, EngineError> {
    if args.contains(&Value::Null) {
        return Ok(Some(Vec::new()));
    }
    let step: Value = match (args.get(2), result) {
        (Some(step), _) => step.clone(),
        (None, PgType::Int4) => Value::Int4(1),
        (None, PgType::Int8) => Value::Int8(1),
        (None, _) => Value::Numeric(Numeric::Finite {
            digits: 1.into(),
            scale: 0,
        }),
    };
    let sign: Ordering = step_sign(args, &step)?;
    let mut values: Vec<Value> = Vec::new();
    let mut current: Option<Value> = Some(args[0].clone());
    while let Some(value) = current {
        let order: Ordering = value_compare(&value, &args[1]);
        if order == sign {
            break;
        }
        if values.len() == limit {
            return Ok(None);
        }
        current = next(&value, &step, (result, session))?;
        values.push(value);
    }
    Ok(Some(values))
}
