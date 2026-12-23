//! Dates, times and timestamps cast to one another, as PostgreSQL 17's casts convert them: an infinite value stays infinite, and a `timestamptz` meets the others in the session's time zone.

use crate::constants::{DATETIME_FIELD_OVERFLOW, END_TIMESTAMP, MIN_TIMESTAMP, USECS_PER_DAY};
use crate::errors::EngineError;
use crate::eval::_helpers::temporal::arithmetic::interval_infinity;
use crate::values::main::local_micros::local_micros;
use crate::values::main::utc_micros::utc_micros;
use crate::values::models::{Interval, PgType, Session, Value, Zone};

/// PostgreSQL's refusal of a date outside the timestamps' range.
fn date_overflow() -> EngineError {
    EngineError::new(DATETIME_FIELD_OVERFLOW, "date out of range for timestamp")
}

/// The session's zone; a statement that reads one is bound only when the engine knows it.
fn zone(session: &Session) -> Zone {
    session.time_zone.unwrap_or(Zone::Fixed(0))
}

/// The microseconds of a date's midnight, refused outside the timestamps' range; an infinite date gives an infinite timestamp.
fn midnight(days: i32) -> Result<i64, EngineError> {
    match days {
        i32::MAX => Ok(i64::MAX),
        i32::MIN => Ok(i64::MIN),
        days => match i64::from(days).checked_mul(USECS_PER_DAY) {
            Some(micros) if (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) => Ok(micros),
            _ => Err(date_overflow()),
        },
    }
}

/// The date of a timestamp's microseconds; an infinite timestamp gives an infinite date.
fn day_of(micros: i64) -> i32 {
    match micros {
        i64::MAX => i32::MAX,
        i64::MIN => i32::MIN,
        micros => i32::try_from(micros.div_euclid(USECS_PER_DAY)).unwrap_or_default(),
    }
}

/// `micros` moved by `moved` unless it is infinite.
fn finite(micros: i64, moved: impl Fn(i64) -> i64) -> i64 {
    match micros {
        i64::MAX | i64::MIN => micros,
        micros => moved(micros),
    }
}

/// A date, time or timestamp `value` cast to `pg_type`, none when PostgreSQL has no such cast.
pub(crate) fn temporal_cast(
    value: &Value,
    pg_type: PgType,
    session: &Session,
) -> Option<Result<Value, EngineError>> {
    let zone: Zone = zone(session);
    let cast: Result<Value, EngineError> = match (value, pg_type) {
        (Value::Date(days), PgType::Timestamp) => midnight(*days).map(Value::Timestamp),
        (Value::Date(days), PgType::TimestampTz) => midnight(*days)
            .map(|micros| Value::TimestampTz(finite(micros, |micros| utc_micros(micros, zone)))),
        (Value::Timestamp(micros), PgType::Date) => Ok(Value::Date(day_of(*micros))),
        (Value::Timestamp(micros), PgType::TimestampTz) => {
            Ok(Value::TimestampTz(finite(*micros, |micros| {
                utc_micros(micros, zone)
            })))
        }
        (Value::Timestamp(micros), PgType::Time) => Ok(match *micros {
            i64::MAX | i64::MIN => Value::Null,
            micros => Value::Time(micros.rem_euclid(USECS_PER_DAY)),
        }),
        (Value::TimestampTz(micros), PgType::Timestamp) => {
            Ok(Value::Timestamp(finite(*micros, |micros| {
                local_micros(micros, zone)
            })))
        }
        (Value::TimestampTz(micros), PgType::Date) => {
            Ok(Value::Date(day_of(finite(*micros, |micros| {
                local_micros(micros, zone)
            }))))
        }
        (Value::TimestampTz(micros), PgType::Time) => Ok(match *micros {
            i64::MAX | i64::MIN => Value::Null,
            micros => Value::Time(local_micros(micros, zone).rem_euclid(USECS_PER_DAY)),
        }),
        (Value::Time(micros), PgType::Interval) => Ok(Value::Interval(Interval {
            months: 0,
            days: 0,
            micros: *micros,
        })),
        (Value::Interval(interval), PgType::Time) => match interval_infinity(interval) {
            Some(_) => Err(EngineError::new(
                DATETIME_FIELD_OVERFLOW,
                "cannot convert infinite interval to time",
            )),
            None => Ok(Value::Time(interval.micros.rem_euclid(USECS_PER_DAY))),
        },
        _ => return None,
    };
    Some(cast)
}
