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
use crate::eval::_helpers::temporal::constructors::{
    make_date, make_interval, make_time, make_timestamp, to_date, to_timestamp, to_timestamp_read,
};
use crate::eval::_helpers::temporal::intervals::{
    age, finiteness, justify_days, justify_hours, justify_interval,
};
use crate::eval::_helpers::temporal::parts::{
    date_part_of_date, date_part_of_midnight, interval_part, time_part, timestamp_part,
};
use crate::eval::_helpers::temporal::to_char::{WrittenZone, timestamp_text};
use crate::eval::_helpers::temporal::trunc::{interval_trunc, timestamp_trunc, timestamptz_trunc};
use crate::values::main::formatted_fields::formatted_fields;
use crate::values::main::local_micros::local_micros;
use crate::values::main::utc_micros::utc_micros;
use crate::values::main::value_text::value_text;
use crate::values::main::zone_named::zone_named;
use crate::values::main::zone_written::zone_written;
use crate::values::models::{CatalogValue, ReadFields, Session, Value, Zone};

/// `to_date` or `to_timestamp` of `text` read with `template`; binding refuses a template the engine does not read.
fn read_with_template(
    op: Op,
    text: &str,
    template: &str,
    session: &Session,
) -> Result<Value, EngineError> {
    let read: ReadFields =
        formatted_fields(text, template).unwrap_or_else(|| Err(unsupported()))?;
    match op {
        Op::ToDate => to_date(&read, text).map(Value::Date),
        _ => to_timestamp_read(&read, zone(session)).map(Value::TimestampTz),
    }
}

/// `to_char`'s text, or NULL when it writes none.
fn written(text: Option<String>) -> Value {
    text.map_or(Value::Null, Value::Text)
}

/// The session's time zone; binding is refused before a call needs one the session lacks.
fn zone(session: &Session) -> Zone {
    session.time_zone.unwrap_or(Zone::Fixed(0))
}

/// `current_time` in `session`: the time of day its transaction started at in its time zone, with the zone's offset then, written as `timetz_out` writes it, the text after the date `timestamptz_out` writes, and sent as `timetz_send` sends it, its microseconds then its offset in seconds west of UTC.
fn current_time(session: &Session) -> Value {
    let zone: Zone = zone(session);
    let micros: i64 = local_micros(session.now, zone).rem_euclid(USECS_PER_DAY);
    let (offset, _) = zone_written(zone, session.now);
    let west: i32 = i32::try_from(-offset).unwrap_or(i32::MIN);
    let written: String = value_text(&Value::TimestampTz(session.now), session).unwrap_or_default();
    let text: &str = written.split_once(' ').map_or("", |(_, time)| time);
    Value::Catalog(Box::new(CatalogValue {
        text: text.to_owned(),
        binary: Some([micros.to_be_bytes().as_slice(), &west.to_be_bytes()].concat()),
    }))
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
        (Op::CurrentTime, _) => Ok(current_time(session)),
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
        (Op::Age, _) => aged(args, session),
        (Op::JustifyHours, [Value::Interval(interval)]) => {
            justify_hours(interval).map(Value::Interval)
        }
        (Op::JustifyDays, [Value::Interval(interval)]) => {
            justify_days(interval).map(Value::Interval)
        }
        (Op::JustifyInterval, [Value::Interval(interval)]) => {
            justify_interval(interval).map(Value::Interval)
        }
        (Op::IsFinite, [value]) => Ok(Value::Bool(finiteness(value)?)),
        (
            Op::MakeDate
            | Op::MakeTime
            | Op::MakeTimestamp
            | Op::MakeTimestampTz
            | Op::MakeInterval,
            _,
        ) => made(op, args, session)?,
        (Op::ToChar, [Value::Timestamp(micros), Value::Text(pattern)]) => {
            Ok(written(timestamp_text(*micros, pattern, None)))
        }
        (Op::ToChar, [Value::TimestampTz(micros), Value::Text(_)])
            if timestamp_infinity(*micros).is_some() =>
        {
            Ok(Value::Null)
        }
        (Op::ToChar, [Value::TimestampTz(micros), Value::Text(pattern)]) => {
            let zone: Zone = zone(session);
            let (offset, abbreviation) = zone_written(zone, *micros);
            let written_zone: WrittenZone = WrittenZone {
                offset,
                abbreviation,
            };
            let local: i64 = local_micros(*micros, zone);
            Ok(written(timestamp_text(local, pattern, Some(&written_zone))))
        }
        (Op::ToDate | Op::ToTimestampText, [Value::Text(text), Value::Text(template)]) => {
            read_with_template(op, text, template, session)
        }
        (Op::ToTimestamp, [Value::Float8(seconds)]) => {
            to_timestamp(*seconds).map(Value::TimestampTz)
        }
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

/// `age(later, earlier)`, or `age(earlier)` from today's midnight, of two `timestamp`s, or of two `timestamptz`s by their local fields in the session's zone.
fn aged(args: &[Value], session: &Session) -> Result<Value, EngineError> {
    let zone: Zone = zone(session);
    let today: i64 = local_micros(session.now, zone).div_euclid(USECS_PER_DAY) * USECS_PER_DAY;
    let local = |micros: i64| match timestamp_infinity(micros) {
        Some(_) => micros,
        None => local_micros(micros, zone),
    };
    let (later, earlier) = match args {
        [Value::Timestamp(later), Value::Timestamp(earlier)] => {
            ((*later, *later), (*earlier, *earlier))
        }
        [Value::Timestamp(earlier)] => ((today, today), (*earlier, *earlier)),
        [Value::TimestampTz(later), Value::TimestampTz(earlier)] => {
            ((*later, local(*later)), (*earlier, local(*earlier)))
        }
        [Value::TimestampTz(earlier)] => {
            let midnight: i64 = utc_micros(today, zone);
            ((midnight, local(midnight)), (*earlier, local(*earlier)))
        }
        _ => return Err(unsupported()),
    };
    age(later, earlier).map(Value::Interval)
}

/// A `make_*` call over its integer and float arguments; none when they are not of its types.
fn made(op: Op, args: &[Value], session: &Session) -> Option<Result<Value, EngineError>> {
    let whole = |index: usize| match args.get(index) {
        Some(Value::Int4(value)) => Some(i64::from(*value)),
        _ => None,
    };
    let float = |index: usize| match args.get(index) {
        Some(Value::Float8(value)) => Some(*value),
        _ => None,
    };
    Some(match op {
        Op::MakeDate => make_date(whole(0)?, whole(1)?, whole(2)?).map(Value::Date),
        Op::MakeTime => make_time(whole(0)?, whole(1)?, float(2)?).map(Value::Time),
        Op::MakeTimestamp | Op::MakeTimestampTz => {
            let local: Result<i64, EngineError> = make_timestamp(
                (whole(0)?, whole(1)?, whole(2)?),
                (whole(3)?, whole(4)?, float(5)?),
            );
            match op {
                Op::MakeTimestamp => local.map(Value::Timestamp),
                _ => local.and_then(|local| {
                    timestamp_held(utc_micros(local, zone(session))).map(Value::TimestampTz)
                }),
            }
        }
        _ => make_interval(
            [
                whole(0)?,
                whole(1)?,
                whole(2)?,
                whole(3)?,
                whole(4)?,
                whole(5)?,
            ],
            float(6)?,
        )
        .map(Value::Interval),
    })
}
