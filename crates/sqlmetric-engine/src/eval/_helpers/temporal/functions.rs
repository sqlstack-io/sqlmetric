//! The date and time functions the engine computes: `date_trunc`, `date_part`, `extract` and the current date and time.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::bind::models::Op;
use crate::constants::{
    INTERNAL_ERROR, INVALID_PARAMETER_VALUE, UNIX_EPOCH_DAYS, USECS_PER_DAY, USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::eval::_helpers::temporal::arithmetic::{
    interval_infinity, timestamp_held, timestamp_infinity,
};
use crate::eval::_helpers::temporal::parts::{
    date_part_of_date, date_part_of_midnight, interval_part, time_part, timestamp_part,
};
use crate::eval::_helpers::temporal::trunc::{interval_trunc, timestamp_trunc, timestamptz_trunc};
use crate::values::main::local_micros::local_micros;
use crate::values::main::utc_micros::utc_micros;
use crate::values::main::value_text::value_text;
use crate::values::main::zone_named::zone_named;
use crate::values::models::{Session, Value, Zone};

/// The session's time zone; binding falls back before a call needs one the session lacks.
fn zone(session: &Session) -> Zone {
    session.time_zone.unwrap_or(Zone::Fixed(0))
}

/// `op` over `args` when it is a date and time function, none otherwise.
pub(crate) fn temporal_function(
    op: Op,
    args: &[Value],
    session: &Session,
) -> Option<Result<Value, EngineError>> {
    let local_now = || local_micros(session.now, zone(session));
    Some(match (op, args) {
        (Op::Now, _) => Ok(Value::TimestampTz(session.now)),
        (Op::StatementTimestamp, _) => Ok(Value::TimestampTz(session.statement_now)),
        (Op::ClockTimestamp, _) => Ok(Value::TimestampTz(clock_now())),
        (Op::LocalTimestamp, _) => Ok(Value::Timestamp(local_now())),
        (Op::LocalTime, _) => Ok(Value::Time(local_now().rem_euclid(USECS_PER_DAY))),
        (Op::CurrentDate, _) => Ok(Value::Date(
            i32::try_from(local_now().div_euclid(USECS_PER_DAY)).unwrap_or_default(),
        )),
        (Op::DateTrunc, [Value::Text(units), Value::Timestamp(micros)]) => {
            timestamp_trunc(units, *micros).map(Value::Timestamp)
        }
        (Op::DateTrunc, [Value::Text(units), Value::TimestampTz(micros)]) => {
            timestamptz_trunc(units, *micros, zone(session)).map(Value::TimestampTz)
        }
        (Op::DateTrunc, [Value::Text(units), Value::Interval(interval)]) => {
            interval_trunc(units, interval).map(Value::Interval)
        }
        (Op::AtTimeZone, [zone, value]) => at_time_zone(zone, value, session),
        (Op::DatePart | Op::Extract, [Value::Text(units), value]) => {
            let exact: bool = op == Op::Extract;
            match value {
                Value::Timestamp(micros) => timestamp_part(units, *micros, None, exact),
                Value::TimestampTz(micros) => {
                    timestamp_part(units, *micros, Some(zone(session)), exact)
                }
                Value::Date(days) if exact => date_part_of_date(units, *days),
                Value::Date(days) => date_part_of_midnight(units, *days),
                Value::Time(micros) => time_part(units, *micros, exact),
                Value::Interval(interval) => interval_part(units, interval, exact),
                _ => return None,
            }
        }
        _ => return None,
    })
}

/// `value AT TIME ZONE zone`: a `timestamp` read as local time in the zone, answering the `timestamptz`, or a `timestamptz` as the zone's local time; an interval zone is a fixed offset east of UTC, refused when infinite or holding months or days. An infinite timestamp stays as it is.
fn at_time_zone(zone: &Value, value: &Value, session: &Session) -> Result<Value, EngineError> {
    let (Value::Timestamp(micros) | Value::TimestampTz(micros)) = value else {
        return Err(unsupported());
    };
    let to_utc: bool = matches!(value, Value::Timestamp(_));
    let answer = |micros: i64| match to_utc {
        true => Value::TimestampTz(micros),
        false => Value::Timestamp(micros),
    };
    if timestamp_infinity(*micros).is_some() {
        return Ok(answer(*micros));
    }
    let moved: i64 = match zone {
        Value::Interval(interval) => {
            let refused = |reason: &str| {
                EngineError::new(
                    INVALID_PARAMETER_VALUE,
                    format!(
                        "interval time zone \"{}\" must {reason}",
                        value_text(zone, session).unwrap_or_default()
                    ),
                )
            };
            if interval_infinity(interval).is_some() {
                return Err(refused("be finite"));
            }
            if interval.months != 0 || interval.days != 0 {
                return Err(refused("not include months or days"));
            }
            let east: i64 = interval.micros / USECS_PER_SEC * USECS_PER_SEC;
            match to_utc {
                true => micros.saturating_sub(east),
                false => micros.saturating_add(east),
            }
        }
        Value::Text(name) => {
            let zone: Zone = zone_named(name).ok_or_else(unsupported)?;
            match to_utc {
                true => utc_micros(*micros, zone),
                false => local_micros(*micros, zone),
            }
        }
        _ => return Err(unsupported()),
    };
    timestamp_held(moved).map(answer)
}

/// The time now, read from the system clock as `clock_timestamp()` reads it, in microseconds from 2000-01-01 UTC.
fn clock_now() -> i64 {
    let unix: i64 = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_micros()).unwrap_or(i64::MAX)
        });
    unix + UNIX_EPOCH_DAYS * USECS_PER_DAY
}

/// The refusal of a call binding does not let through.
fn unsupported() -> EngineError {
    EngineError::new(INTERNAL_ERROR, "unsupported temporal call")
}
