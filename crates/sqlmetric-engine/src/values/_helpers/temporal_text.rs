//! Dates, times, timestamps and intervals read from text and written as text, as PostgreSQL 17's input and output functions read and write them in the ISO `DateStyle` and `postgres` `IntervalStyle`.

use crate::constants::{
    DATE_END_JULIAN, DATETIME_FIELD_OVERFLOW, END_TIMESTAMP, INTERVAL_FIELD_OVERFLOW,
    INVALID_DATETIME_FORMAT, MIN_TIMESTAMP, MONTHS_PER_YEAR, SECS_PER_HOUR, SECS_PER_MINUTE,
    UNIX_EPOCH_DAYS, USECS_PER_DAY, USECS_PER_HOUR, USECS_PER_MINUTE, USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::values::_helpers::calendar::{date_days, date_text, date_to_julian, days_date};
use crate::values::_helpers::datetime_input::{Fields, Special, Unread, datetime_fields};
use crate::values::_helpers::interval_input::interval_fields;
use crate::values::_helpers::zones::{local_offset, utc_offset};
use crate::values::models::{Interval, PgType, Session, Value, Zone};

/// Text the engine does not read as a value: PostgreSQL's refusal of it, or none when it is a form the engine leaves to the fallback.
pub(crate) type TextFailure = Option<EngineError>;

/// The name PostgreSQL's date and time input functions give their type in an error.
pub(crate) fn input_name(pg_type: PgType) -> &'static str {
    match pg_type {
        PgType::Date => "date",
        PgType::Time => "time",
        PgType::Timestamp => "timestamp",
        PgType::TimestampTz => "timestamp with time zone",
        _ => "interval",
    }
}

/// PostgreSQL's refusal of `text` as a value of `pg_type` for `unread`, none for a form the engine does not read.
fn refusal(unread: Unread, text: &str, pg_type: PgType) -> TextFailure {
    match (unread, pg_type) {
        (Unread::Unsupported, _) => None,
        (Unread::Syntax, _) => Some(EngineError::new(
            INVALID_DATETIME_FORMAT,
            format!(
                "invalid input syntax for type {}: \"{text}\"",
                input_name(pg_type)
            ),
        )),
        (Unread::FieldRange, PgType::Interval) => Some(EngineError::new(
            INTERVAL_FIELD_OVERFLOW,
            format!("interval field value out of range: \"{text}\""),
        )),
        (Unread::OutOfRange, PgType::Interval) => Some(EngineError::new(
            DATETIME_FIELD_OVERFLOW,
            "interval out of range",
        )),
        (Unread::OutOfRange, _) => out_of_range(text, pg_type),
        (Unread::FieldRange, _) => Some(EngineError::new(
            DATETIME_FIELD_OVERFLOW,
            format!("date/time field value out of range: \"{text}\""),
        )),
    }
}

/// PostgreSQL's refusal of a date or timestamp outside its type's range.
fn out_of_range(text: &str, pg_type: PgType) -> TextFailure {
    let name: &str = match pg_type {
        PgType::Date => "date",
        _ => "timestamp",
    };
    Some(EngineError::new(
        DATETIME_FIELD_OVERFLOW,
        format!("{name} out of range: \"{text}\""),
    ))
}

/// The session's time zone, or none so the statement falls back when the engine does not know it.
fn zone(session: &Session) -> Result<Zone, TextFailure> {
    session.time_zone.ok_or(None)
}

/// The local time, in microseconds from 2000-01-01, of the UTC instant `micros` in `zone`.
pub(crate) fn local_micros(micros: i64, zone: Zone) -> i64 {
    micros + utc_offset(zone, micros) * USECS_PER_SEC
}

/// The UTC instant of the local time `micros` in `zone`.
pub(crate) fn utc_micros(micros: i64, zone: Zone) -> i64 {
    micros - local_offset(zone, micros) * USECS_PER_SEC
}

/// The local date, in days from 2000-01-01, of the session's `now`, moved by `days`.
fn today(session: &Session, days: i64) -> Result<i64, TextFailure> {
    Ok(local_micros(session.now, zone(session)?).div_euclid(USECS_PER_DAY) + days)
}

/// Whether a date `days` from 2000-01-01 is one PostgreSQL's calendar reads, as its `IS_VALID_JULIAN` checks before it builds a timestamp.
fn valid_julian(days: i64) -> bool {
    (0..DATE_END_JULIAN).contains(&(days + crate::constants::POSTGRES_EPOCH_JDATE))
}

/// `text` read as a value of the date or time type `pg_type` in `session`.
pub(crate) fn temporal_from_text(
    text: &str,
    pg_type: PgType,
    session: &Session,
) -> Result<Value, TextFailure> {
    if pg_type == PgType::Interval {
        return interval_fields(text)
            .map(Value::Interval)
            .map_err(|unread| refusal(unread, text, pg_type));
    }
    let fields: Fields = datetime_fields(text, pg_type == PgType::Time)
        .map_err(|unread| refusal(unread, text, pg_type))?;
    let syntax = || refusal(Unread::Syntax, text, pg_type);
    if let Some(special) = fields.special {
        return special_value(special, pg_type, session).ok_or_else(syntax)?;
    }
    let local_days = || -> Result<i64, TextFailure> {
        let (year, month, day) = fields.date.ok_or_else(syntax)?;
        Ok(date_days(year, month, day))
    };
    match pg_type {
        PgType::Date => {
            let (year, month, day) = fields.date.ok_or_else(syntax)?;
            match (0..DATE_END_JULIAN).contains(&date_to_julian(year, month, day)) {
                true => Ok(Value::Date(
                    i32::try_from(date_days(year, month, day)).unwrap_or_default(),
                )),
                false => Err(out_of_range(text, pg_type)),
            }
        }
        PgType::Time if fields.date.is_some() || fields.zone.is_some() => Err(None),
        PgType::Time => fields.time.map(Value::Time).ok_or_else(syntax),
        PgType::Timestamp => {
            let days: i64 = local_days()?;
            let micros: i64 = days
                .checked_mul(USECS_PER_DAY)
                .and_then(|micros| micros.checked_add(fields.time.unwrap_or(0)))
                .ok_or_else(|| out_of_range(text, pg_type))?;
            match valid_julian(days) && (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) {
                true => Ok(Value::Timestamp(micros)),
                false => Err(out_of_range(text, pg_type)),
            }
        }
        _ => {
            let days: i64 = local_days()?;
            let local: i64 = days
                .checked_mul(USECS_PER_DAY)
                .and_then(|micros| micros.checked_add(fields.time.unwrap_or(0)))
                .ok_or_else(|| out_of_range(text, pg_type))?;
            let zone: Zone = match fields.zone {
                Some(zone) => zone,
                None => zone(session)?,
            };
            if !valid_julian(days) {
                return Err(out_of_range(text, pg_type));
            }
            let micros: i64 = utc_micros(local, zone);
            match (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) {
                true => Ok(Value::TimestampTz(micros)),
                false => Err(out_of_range(text, pg_type)),
            }
        }
    }
}

/// The value a special word reads as for `pg_type`, none when the type does not read it.
fn special_value(
    special: Special,
    pg_type: PgType,
    session: &Session,
) -> Option<Result<Value, TextFailure>> {
    let epoch_days: i64 = UNIX_EPOCH_DAYS;
    let day = |offset: i64| today(session, offset);
    let midnight = |offset: i64| -> Result<i64, TextFailure> { Ok(day(offset)? * USECS_PER_DAY) };
    let value: Result<Value, TextFailure> = match (special, pg_type) {
        (Special::Infinity, PgType::Date) => Ok(Value::Date(i32::MAX)),
        (Special::NegativeInfinity, PgType::Date) => Ok(Value::Date(i32::MIN)),
        (Special::Infinity, PgType::Timestamp) => Ok(Value::Timestamp(i64::MAX)),
        (Special::NegativeInfinity, PgType::Timestamp) => Ok(Value::Timestamp(i64::MIN)),
        (Special::Infinity, PgType::TimestampTz) => Ok(Value::TimestampTz(i64::MAX)),
        (Special::NegativeInfinity, PgType::TimestampTz) => Ok(Value::TimestampTz(i64::MIN)),
        (Special::Epoch, PgType::Date) => Ok(Value::Date(epoch_days as i32)),
        (Special::Epoch, PgType::Timestamp) => Ok(Value::Timestamp(epoch_days * USECS_PER_DAY)),
        (Special::Epoch, PgType::TimestampTz) => Ok(Value::TimestampTz(epoch_days * USECS_PER_DAY)),
        (Special::Now | Special::Today, PgType::Date) => {
            day(0).map(|days| Value::Date(days as i32))
        }
        (Special::Tomorrow, PgType::Date) => day(1).map(|days| Value::Date(days as i32)),
        (Special::Yesterday, PgType::Date) => day(-1).map(|days| Value::Date(days as i32)),
        (Special::Now, PgType::Timestamp) => {
            zone(session).map(|zone| Value::Timestamp(local_micros(session.now, zone)))
        }
        (Special::Now, PgType::TimestampTz) => Ok(Value::TimestampTz(session.now)),
        (Special::Today | Special::Tomorrow | Special::Yesterday, PgType::Timestamp) => {
            midnight(day_offset(special)).map(Value::Timestamp)
        }
        (Special::Today | Special::Tomorrow | Special::Yesterday, PgType::TimestampTz) => {
            zone(session).and_then(|zone| {
                midnight(day_offset(special))
                    .map(|local| Value::TimestampTz(utc_micros(local, zone)))
            })
        }
        (Special::Allballs, PgType::Time) => Ok(Value::Time(0)),
        (Special::Now, PgType::Time) => zone(session)
            .map(|zone| Value::Time(local_micros(session.now, zone).rem_euclid(USECS_PER_DAY))),
        _ => return None,
    };
    Some(value)
}

/// The days `today`, `tomorrow` and `yesterday` are from today.
fn day_offset(special: Special) -> i64 {
    match special {
        Special::Tomorrow => 1,
        Special::Yesterday => -1,
        _ => 0,
    }
}

/// A time of day, microseconds from midnight, as `HH:MM:SS` with its fraction's places, trailing zeros dropped.
pub(crate) fn clock_text(micros: i64) -> String {
    let (hours, rest) = (micros / USECS_PER_HOUR, micros % USECS_PER_HOUR);
    let (minutes, rest) = (rest / USECS_PER_MINUTE, rest % USECS_PER_MINUTE);
    format!(
        "{:02}:{:02}:{}",
        hours.abs(),
        minutes.abs(),
        seconds_text(rest.abs())
    )
}

/// Seconds and their fraction, in microseconds, as `SS[.ffffff]` with trailing zeros dropped.
fn seconds_text(micros: i64) -> String {
    let (seconds, fraction) = (micros / USECS_PER_SEC, micros % USECS_PER_SEC);
    match fraction {
        0 => format!("{seconds:02}"),
        _ => format!(
            "{seconds:02}.{}",
            format!("{fraction:06}").trim_end_matches('0')
        ),
    }
}

/// A date, in days from 2000-01-01, as PostgreSQL writes it.
pub(crate) fn date_value_text(days: i32) -> String {
    match days {
        i32::MAX => "infinity".to_owned(),
        i32::MIN => "-infinity".to_owned(),
        _ => {
            let (year, month, day) = days_date(i64::from(days));
            date_text(year, month, day)
        }
    }
}

/// A timestamp, in microseconds from 2000-01-01, as PostgreSQL writes it, with the zone offset `offset` in seconds east of UTC after its time when it is a `timestamptz`.
pub(crate) fn timestamp_value_text(micros: i64, offset: Option<i64>) -> String {
    match micros {
        i64::MAX => return "infinity".to_owned(),
        i64::MIN => return "-infinity".to_owned(),
        _ => {}
    }
    let local: i64 = micros + offset.unwrap_or(0) * USECS_PER_SEC;
    let (year, month, day) = days_date(local.div_euclid(USECS_PER_DAY));
    let (shown, era): (i64, &str) = match year > 0 {
        true => (year, ""),
        false => (1 - year, " BC"),
    };
    format!(
        "{shown:04}-{month:02}-{day:02} {}{}{era}",
        clock_text(local.rem_euclid(USECS_PER_DAY)),
        offset.map(offset_text).unwrap_or_default()
    )
}

/// A zone offset in seconds east of UTC, as `+HH`, `+HH:MM` or `+HH:MM:SS`.
pub(crate) fn offset_text(offset: i64) -> String {
    let sign: char = match offset < 0 {
        true => '-',
        false => '+',
    };
    let offset: i64 = offset.abs();
    let (hours, minutes, seconds) = (
        offset / SECS_PER_HOUR,
        offset % SECS_PER_HOUR / SECS_PER_MINUTE,
        offset % SECS_PER_MINUTE,
    );
    match (minutes, seconds) {
        (0, 0) => format!("{sign}{hours:02}"),
        (_, 0) => format!("{sign}{hours:02}:{minutes:02}"),
        _ => format!("{sign}{hours:02}:{minutes:02}:{seconds:02}"),
    }
}

/// An interval as PostgreSQL's `postgres` `IntervalStyle` writes it.
pub(crate) fn interval_value_text(interval: &Interval) -> String {
    if interval.months == i32::MAX && interval.days == i32::MAX && interval.micros == i64::MAX {
        return "infinity".to_owned();
    }
    if interval.months == i32::MIN && interval.days == i32::MIN && interval.micros == i64::MIN {
        return "-infinity".to_owned();
    }
    let months: i64 = i64::from(interval.months);
    let mut text: String = String::new();
    let mut zero: bool = true;
    let mut before: bool = false;
    for (value, unit) in [
        (months / MONTHS_PER_YEAR, "year"),
        (months % MONTHS_PER_YEAR, "mon"),
        (i64::from(interval.days), "day"),
    ] {
        if value == 0 {
            continue;
        }
        let plural: &str = match value != 1 {
            true => "s",
            false => "",
        };
        let space: &str = match zero {
            true => "",
            false => " ",
        };
        let plus: &str = match before && value > 0 {
            true => "+",
            false => "",
        };
        text += &format!("{space}{plus}{value} {unit}{plural}");
        before = value < 0;
        zero = false;
    }
    if zero || interval.micros != 0 {
        let sign: &str = match (interval.micros < 0, before) {
            (true, _) => "-",
            (false, true) => "+",
            _ => "",
        };
        let space: &str = match zero {
            true => "",
            false => " ",
        };
        text += &format!("{space}{sign}{}", clock_text(interval.micros));
    }
    text
}
