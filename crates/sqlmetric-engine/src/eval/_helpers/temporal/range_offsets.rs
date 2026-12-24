//! The `in_range` support functions of the date and time types past their offset checks, as PostgreSQL 17's `in_range_time_interval`, `in_range_date_interval`, `in_range_timestamp_interval`, `in_range_timestamptz_interval` and `in_range_interval_interval` decide them.

use std::cmp::Ordering;

use crate::bind::models::Op;
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::range_offsets::invalid_size;
use crate::eval::_helpers::temporal::arithmetic::{
    date_timestamp, interval_infinity, interval_span, temporal_call, timestamp_infinity,
};
use crate::values::models::{Interval, Session, Value};

/// `in_range_time_interval` past its offset check: the offset's time part alone, a sum past the type's integer range holding every value below it.
pub(crate) fn time_in_range(value: i64, base: i64, offset: i64, (sub, less): (bool, bool)) -> bool {
    let sum: i64 = match sub {
        true => base - offset,
        false => match base.checked_add(offset) {
            Some(sum) => sum,
            None => return less,
        },
    };
    match less {
        true => value <= sum,
        false => value >= sum,
    }
}

/// Which infinity `value`, a timestamp or interval, is, if any.
fn infinity(value: &Value) -> Option<Ordering> {
    match value {
        Value::Timestamp(micros) | Value::TimestampTz(micros) => timestamp_infinity(*micros),
        Value::Interval(interval) => interval_infinity(interval),
        _ => None,
    }
}

/// The order of two timestamps of one type, or two intervals as `interval_cmp_internal` orders them; none for other values.
fn order(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Timestamp(left), Value::Timestamp(right))
        | (Value::TimestampTz(left), Value::TimestampTz(right)) => Some(left.cmp(right)),
        (Value::Interval(left), Value::Interval(right)) => {
            Some(interval_span(left).cmp(&interval_span(right)))
        }
        _ => None,
    }
}

/// `in_range` of a date, timestamp, `timestamptz` or interval: dates read as their midnights, refused past the timestamps' range, before a negative offset is refused with 22013; a base an infinite offset moves past its own infinity holding every value; else the base moved by the offset as `+` and `-` move it in `session`, refused where they refuse it.
pub(crate) fn temporal_in_range(
    (value, base): (&Value, &Value),
    offset: &Interval,
    (sub, less): (bool, bool),
    session: &Session,
) -> Result<bool, EngineError> {
    let (value, base): (Value, Value) = match (value, base) {
        (Value::Date(value), Value::Date(base)) => (
            Value::Timestamp(date_timestamp(*value)?),
            Value::Timestamp(date_timestamp(*base)?),
        ),
        _ => (value.clone(), base.clone()),
    };
    if interval_span(offset) < 0 {
        return Err(invalid_size());
    }
    let past: Ordering = match sub {
        true => Ordering::Greater,
        false => Ordering::Less,
    };
    if interval_infinity(offset) == Some(Ordering::Greater) && infinity(&base) == Some(past) {
        return Ok(true);
    }
    let op: Op = match sub {
        true => Op::Subtract,
        false => Op::Add,
    };
    let Some(sum) = temporal_call(op, &[base, Value::Interval(*offset)], session) else {
        return Ok(false);
    };
    let Some(ordering) = order(&value, &sum?) else {
        return Ok(false);
    };
    Ok(match less {
        true => ordering != Ordering::Greater,
        false => ordering != Ordering::Less,
    })
}
