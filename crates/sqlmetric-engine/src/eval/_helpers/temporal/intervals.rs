//! `age`, `justify_hours`, `justify_days`, `justify_interval` and `isfinite`, as PostgreSQL 17's `timestamp_age`, `timestamptz_age`, `interval_justify_*` and `*_finite` compute them.

use std::cmp::Ordering;

use crate::constants::{
    DAYS_PER_MONTH, HOURS_PER_DAY, MINUTES_PER_HOUR, MONTHS_PER_YEAR, SECS_PER_MINUTE,
    USECS_PER_DAY, USECS_PER_HOUR, USECS_PER_MINUTE, USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::eval::_helpers::temporal::arithmetic::{
    interval_infinity, out_of_range, timestamp_infinity,
};
use crate::eval::_helpers::temporal::fields::{Fields, fields};
use crate::values::main::month_days::month_days;
use crate::values::models::{Interval, Value};

/// The infinite intervals.
const INTERVAL_INFINITY: Interval = Interval {
    months: i32::MAX,
    days: i32::MAX,
    micros: i64::MAX,
};
const INTERVAL_NEGATIVE_INFINITY: Interval = Interval {
    months: i32::MIN,
    days: i32::MIN,
    micros: i64::MIN,
};

/// The differences of two timestamps' fields, from years down to microseconds, as `timestamp_age` carries them.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    year: i64,
    month: i64,
    day: i64,
    hour: i64,
    minute: i64,
    second: i64,
    micros: i64,
}

impl Span {
    /// Each field negated.
    fn negated(self) -> Self {
        Self {
            year: -self.year,
            month: -self.month,
            day: -self.day,
            hour: -self.hour,
            minute: -self.minute,
            second: -self.second,
            micros: -self.micros,
        }
    }
}

/// `age(later, earlier)` of two timestamps given as UTC instants or local times, `later_fields` and `earlier_fields` being their local fields: their difference in years, months and days, then time, each field carried into the next larger as PostgreSQL carries it, a day borrowing the days of the month of the earlier of the two. Infinite timestamps give an infinite interval, and equal infinities are refused.
pub(crate) fn age(
    (later, later_local): (i64, i64),
    (earlier, earlier_local): (i64, i64),
) -> Result<Interval, EngineError> {
    match (timestamp_infinity(later), timestamp_infinity(earlier)) {
        (Some(left), Some(right)) if left == right => return Err(out_of_range("interval")),
        (Some(Ordering::Less), _) | (_, Some(Ordering::Greater)) => {
            return Ok(INTERVAL_NEGATIVE_INFINITY);
        }
        (Some(_), _) | (_, Some(_)) => return Ok(INTERVAL_INFINITY),
        (None, None) => {}
    }
    let (first, second): (Fields, Fields) = (fields(later_local), fields(earlier_local));
    let backwards: bool = later < earlier;
    let mut span: Span = Span {
        year: first.year - second.year,
        month: first.month - second.month,
        day: first.day - second.day,
        hour: first.hour - second.hour,
        minute: first.minute - second.minute,
        second: first.second - second.second,
        micros: first.micros - second.micros,
    };
    if backwards {
        span = span.negated();
    }
    let borrowed: &Fields = match backwards {
        true => &first,
        false => &second,
    };
    span = carried(span, month_days(borrowed.year, borrowed.month));
    if backwards {
        span = span.negated();
    }
    let months: i32 = i32::try_from(span.year * MONTHS_PER_YEAR + span.month)
        .map_err(|_| out_of_range("interval"))?;
    let days: i32 = i32::try_from(span.day).map_err(|_| out_of_range("interval"))?;
    let micros: i64 = span
        .hour
        .checked_mul(USECS_PER_HOUR)
        .and_then(|micros| micros.checked_add(span.minute * USECS_PER_MINUTE))
        .and_then(|micros| micros.checked_add(span.second * USECS_PER_SEC))
        .and_then(|micros| micros.checked_add(span.micros))
        .ok_or_else(|| out_of_range("interval"))?;
    let interval: Interval = Interval {
        months,
        days,
        micros,
    };
    match interval_infinity(&interval) {
        Some(_) => Err(out_of_range("interval")),
        None => Ok(interval),
    }
}

/// `span` with each negative field made up from the next larger, a day from `borrowed_days`.
fn carried(span: Span, borrowed_days: i64) -> Span {
    let mut span: Span = span;
    while span.micros < 0 {
        span.micros += USECS_PER_SEC;
        span.second -= 1;
    }
    while span.second < 0 {
        span.second += SECS_PER_MINUTE;
        span.minute -= 1;
    }
    while span.minute < 0 {
        span.minute += MINUTES_PER_HOUR;
        span.hour -= 1;
    }
    while span.hour < 0 {
        span.hour += HOURS_PER_DAY;
        span.day -= 1;
    }
    while span.day < 0 {
        span.day += borrowed_days;
        span.month -= 1;
    }
    while span.month < 0 {
        span.month += MONTHS_PER_YEAR;
        span.year -= 1;
    }
    span
}

/// `days` plus `added`, refused past the type's range.
fn days_plus(days: i32, added: i64) -> Result<i32, EngineError> {
    i32::try_from(i64::from(days) + added).map_err(|_| out_of_range("interval"))
}

/// `months` plus `added`, refused past the type's range.
fn months_plus(months: i32, added: i64) -> Result<i32, EngineError> {
    i32::try_from(i64::from(months) + added).map_err(|_| out_of_range("interval"))
}

/// `justify_hours(interval)`: its whole days of time moved to its days, the time then taking the days' sign.
pub(crate) fn justify_hours(interval: &Interval) -> Result<Interval, EngineError> {
    if interval_infinity(interval).is_some() {
        return Ok(*interval);
    }
    let whole_days: i64 = interval.micros / USECS_PER_DAY;
    Ok(signed_with_days(Interval {
        months: interval.months,
        days: days_plus(interval.days, whole_days)?,
        micros: interval.micros - whole_days * USECS_PER_DAY,
    }))
}

/// `justify_days(interval)`: its whole 30-day months moved to its months, the days then taking the months' sign.
pub(crate) fn justify_days(interval: &Interval) -> Result<Interval, EngineError> {
    if interval_infinity(interval).is_some() {
        return Ok(*interval);
    }
    let whole_months: i64 = i64::from(interval.days) / DAYS_PER_MONTH;
    let mut justified: Interval = Interval {
        months: months_plus(interval.months, whole_months)?,
        days: interval.days - i32::try_from(whole_months * DAYS_PER_MONTH).unwrap_or_default(),
        micros: interval.micros,
    };
    match justified.months.cmp(&0) {
        Ordering::Greater if justified.days < 0 => {
            justified.days += i32::try_from(DAYS_PER_MONTH).unwrap_or_default();
            justified.months -= 1;
        }
        Ordering::Less if justified.days > 0 => {
            justified.days -= i32::try_from(DAYS_PER_MONTH).unwrap_or_default();
            justified.months += 1;
        }
        _ => {}
    }
    Ok(justified)
}

/// `justify_interval(interval)`: whole days of time moved to days and whole 30-day months to months, every field then taking the sign of the whole.
pub(crate) fn justify_interval(interval: &Interval) -> Result<Interval, EngineError> {
    if interval_infinity(interval).is_some() {
        return Ok(*interval);
    }
    let month_days: i32 = i32::try_from(DAYS_PER_MONTH).unwrap_or_default();
    let mut justified: Interval = *interval;
    if (justified.days > 0 && justified.micros > 0) || (justified.days < 0 && justified.micros < 0)
    {
        let whole_months: i32 = justified.days / month_days;
        justified.days -= whole_months * month_days;
        justified.months = months_plus(justified.months, i64::from(whole_months))?;
    }
    let whole_days: i64 = justified.micros / USECS_PER_DAY;
    justified.micros -= whole_days * USECS_PER_DAY;
    justified.days = days_plus(justified.days, whole_days)?;
    let whole_months: i32 = justified.days / month_days;
    justified.days -= whole_months * month_days;
    justified.months = months_plus(justified.months, i64::from(whole_months))?;
    if justified.months > 0 && (justified.days < 0 || (justified.days == 0 && justified.micros < 0))
    {
        justified.days += month_days;
        justified.months -= 1;
    } else if justified.months < 0
        && (justified.days > 0 || (justified.days == 0 && justified.micros > 0))
    {
        justified.days -= month_days;
        justified.months += 1;
    }
    Ok(signed_with_days(justified))
}

/// `interval` with its time given the sign of its days, a day moved between them when they differ.
fn signed_with_days(interval: Interval) -> Interval {
    match (interval.days.cmp(&0), interval.micros.cmp(&0)) {
        (Ordering::Greater, Ordering::Less) => Interval {
            days: interval.days - 1,
            micros: interval.micros + USECS_PER_DAY,
            ..interval
        },
        (Ordering::Less, Ordering::Greater) => Interval {
            days: interval.days + 1,
            micros: interval.micros - USECS_PER_DAY,
            ..interval
        },
        _ => interval,
    }
}

/// `isfinite(value)`: false for `infinity` and `-infinity`.
pub(crate) fn finiteness(value: &Value) -> Option<bool> {
    match value {
        Value::Date(days) => Some(*days != i32::MAX && *days != i32::MIN),
        Value::Timestamp(micros) | Value::TimestampTz(micros) => {
            Some(timestamp_infinity(*micros).is_none())
        }
        Value::Interval(interval) => Some(interval_infinity(interval).is_none()),
        _ => None,
    }
}
