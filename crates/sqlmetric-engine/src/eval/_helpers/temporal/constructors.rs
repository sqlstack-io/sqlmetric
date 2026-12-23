//! `make_date`, `make_time`, `make_timestamp`, `make_interval` and `to_timestamp(double precision)`, as PostgreSQL 17's `make_date`, `make_time`, `make_timestamp_internal`, `make_interval` and `float8_timestamptz` compute them, with their refusals.

use crate::constants::{
    DATE_END_JULIAN, DATETIME_FIELD_OVERFLOW, DAYS_PER_WEEK, END_TIMESTAMP, FLOAT_ZERO,
    MIN_TIMESTAMP, MINUTES_PER_HOUR, MONTHS_PER_YEAR, NUMERIC_VALUE_OUT_OF_RANGE,
    POSTGRES_EPOCH_JDATE, SECS_PER_MINUTE, UNIX_EPOCH_DAYS, USECS_PER_DAY, USECS_PER_HOUR,
    USECS_PER_MINUTE, USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::eval::_helpers::temporal::arithmetic::{interval_infinity, out_of_range};
use crate::values::main::date_days::date_days;
use crate::values::main::month_days::month_days;
use crate::values::main::utc_micros::utc_micros;
use crate::values::models::Interval;
use crate::values::models::ReadFields;
use crate::values::models::Zone;

/// The digits of a second's fraction a timestamp holds.
const FRACTION_DIGITS: u32 = 6;

/// The first and last years of the Julian days PostgreSQL computes, and the months they start and end in.
const JULIAN_MIN_YEAR: i64 = -4713;
const JULIAN_MIN_MONTH: i64 = 11;
const JULIAN_MAX_YEAR: i64 = 5_874_898;
const JULIAN_MAX_MONTH: i64 = 6;
/// The significant digits C's `%g` writes.
const G_DIGITS: usize = 6;

/// `value` as C's `%g` writes it in PostgreSQL's messages: six significant digits, without trailing zeros, with an exponent below 1e-4 and from 1e6.
fn g_text(value: f64) -> String {
    if !value.is_finite() {
        return match (value.is_nan(), value.is_sign_negative()) {
            (true, _) => "nan".to_owned(),
            (false, true) => "-inf".to_owned(),
            (false, false) => "inf".to_owned(),
        };
    }
    let scientific: String = format!("{value:.prec$e}", prec = G_DIGITS - 1);
    let (mantissa, exponent) = scientific.split_once('e').unwrap_or((&scientific, "0"));
    let Ok(exponent) = exponent.parse::<i64>() else {
        return scientific;
    };
    let trimmed = |number: &str| -> String {
        match number.contains('.') {
            true => number
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_owned(),
            false => number.to_owned(),
        }
    };
    let digits: i64 = i64::try_from(G_DIGITS).unwrap_or_default();
    let text: String = match (-4..digits).contains(&exponent) {
        true => trimmed(&format!(
            "{value:.prec$}",
            prec = usize::try_from(digits - 1 - exponent).unwrap_or_default()
        )),
        false => format!(
            "{}e{}{:02}",
            trimmed(mantissa),
            match exponent < 0 {
                true => '-',
                false => '+',
            },
            exponent.abs()
        ),
    };
    text
}

/// `year`-`month`-`day` checked as PostgreSQL's `ValidateDate` checks a date's fields, a negative year read as BC: the year as PostgreSQL keeps it (year 0 being 1 BC) when they hold, and the year it reached otherwise, for the message.
fn validated(year: i64, month: i64, day: i64) -> Result<i64, i64> {
    let (kept, before_christ): (i64, bool) = match year < 0 {
        true => (-year, true),
        false => (year, false),
    };
    if kept <= 0 {
        return Err(kept);
    }
    let kept: i64 = match before_christ {
        true => -(kept - 1),
        false => kept,
    };
    let valid: bool = (1..=MONTHS_PER_YEAR).contains(&month)
        && (1..=31).contains(&day)
        && day <= month_days(kept, month);
    match valid {
        true => Ok(kept),
        false => Err(kept),
    }
}

/// Whether PostgreSQL's Julian day routines compute `year`-`month`, its `IS_VALID_JULIAN`.
fn valid_julian(year: i64, month: i64) -> bool {
    (year > JULIAN_MIN_YEAR || (year == JULIAN_MIN_YEAR && month >= JULIAN_MIN_MONTH))
        && (year < JULIAN_MAX_YEAR || (year == JULIAN_MAX_YEAR && month < JULIAN_MAX_MONTH))
}

/// A refusal with PostgreSQL's code for a date or time field or value out of range.
fn overflow(message: String) -> EngineError {
    EngineError::new(DATETIME_FIELD_OVERFLOW, message)
}

/// `make_date(year, month, day)`, a negative year being BC: its days from 2000-01-01.
pub(crate) fn make_date(year: i64, month: i64, day: i64) -> Result<i32, EngineError> {
    let kept: i64 = validated(year, month, day).map_err(|reached: i64| {
        overflow(format!(
            "date field value out of range: {reached}-{month:02}-{day:02}"
        ))
    })?;
    let refused = || overflow(format!("date out of range: {kept}-{month:02}-{day:02}"));
    if !valid_julian(kept, month) {
        return Err(refused());
    }
    let days: i64 = date_days(kept, month, day);
    match (-POSTGRES_EPOCH_JDATE..DATE_END_JULIAN - POSTGRES_EPOCH_JDATE).contains(&days) {
        true => i32::try_from(days).map_err(|_| refused()),
        false => Err(refused()),
    }
}

/// The microseconds of `hour`:`minute`:`second`, none when PostgreSQL's `float_time_overflows` refuses them: an hour from 0 to 24, a minute below 60, seconds up to 60, and no more than a day in all.
fn clock_micros(hour: i64, minute: i64, second: f64) -> Option<i64> {
    if !(0..=24).contains(&hour) || !(0..MINUTES_PER_HOUR).contains(&minute) || second.is_nan() {
        return None;
    }
    let micros: f64 = (second * USECS_PER_SEC as f64).round_ties_even();
    if micros < FLOAT_ZERO || micros > (SECS_PER_MINUTE * USECS_PER_SEC) as f64 {
        return None;
    }
    let total: i64 =
        (hour * MINUTES_PER_HOUR + minute) * SECS_PER_MINUTE * USECS_PER_SEC + micros as i64;
    (total <= USECS_PER_DAY).then_some(total)
}

/// `make_time(hour, minute, second)`: its microseconds from midnight.
pub(crate) fn make_time(hour: i64, minute: i64, second: f64) -> Result<i64, EngineError> {
    clock_micros(hour, minute, second).ok_or_else(|| {
        overflow(format!(
            "time field value out of range: {hour}:{minute:02}:{:0>2}",
            g_text(second)
        ))
    })
}

/// `make_timestamp(year, month, day, hour, minute, second)`, a negative year being BC: its microseconds from 2000-01-01.
pub(crate) fn make_timestamp(
    (year, month, day): (i64, i64, i64),
    (hour, minute, second): (i64, i64, f64),
) -> Result<i64, EngineError> {
    let kept: i64 = validated(year, month, day).map_err(|_| {
        overflow(format!(
            "date field value out of range: {year}-{month:02}-{day:02}"
        ))
    })?;
    if !valid_julian(kept, month) {
        return Err(overflow(format!(
            "date out of range: {year}-{month:02}-{day:02}"
        )));
    }
    let time: i64 = clock_micros(hour, minute, second).ok_or_else(|| {
        overflow(format!(
            "time field value out of range: {hour}:{minute:02}:{:0>2}",
            g_text(second)
        ))
    })?;
    let micros: i128 =
        i128::from(date_days(kept, month, day)) * i128::from(USECS_PER_DAY) + i128::from(time);
    match i64::try_from(micros) {
        Ok(micros) if (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) => Ok(micros),
        _ => Err(overflow(format!(
            "timestamp out of range: {year}-{month:02}-{day:02} {hour}:{minute:02}:{:0>2}",
            g_text(second)
        ))),
    }
}

/// `to_date(text, template)` of what `read` holds, read from `text`: its days from 2000-01-01, refused outside the dates' range.
pub(crate) fn to_date(read: &ReadFields, text: &str) -> Result<i32, EngineError> {
    let refused = || overflow(format!("date out of range: \"{text}\""));
    if !valid_julian(read.year, read.month) {
        return Err(refused());
    }
    let days: i64 = date_days(read.year, read.month, read.day);
    match (-POSTGRES_EPOCH_JDATE..DATE_END_JULIAN - POSTGRES_EPOCH_JDATE).contains(&days) {
        true => i32::try_from(days).map_err(|_| refused()),
        false => Err(refused()),
    }
}

/// `to_timestamp(text, template)` of what `read` holds, a local time in `zone`: its UTC instant in microseconds from 2000-01-01, rounded to the digits `FF1` to `FF6` read, refused outside the timestamps' range.
pub(crate) fn to_timestamp_read(read: &ReadFields, zone: Zone) -> Result<i64, EngineError> {
    let refused = || overflow("timestamp out of range".to_owned());
    if !valid_julian(read.year, read.month) {
        return Err(refused());
    }
    let clock: i64 = (read.hour * MINUTES_PER_HOUR + read.minute) * SECS_PER_MINUTE * USECS_PER_SEC
        + read.second * USECS_PER_SEC
        + read.micros;
    let local: i128 = i128::from(date_days(read.year, read.month, read.day))
        * i128::from(USECS_PER_DAY)
        + i128::from(clock);
    let local: i64 = i64::try_from(local).map_err(|_| refused())?;
    let utc: i64 = utc_micros(local, zone);
    if !(MIN_TIMESTAMP..END_TIMESTAMP).contains(&utc) {
        return Err(refused());
    }
    if !(1..FRACTION_DIGITS).contains(&read.precision) {
        return Ok(utc);
    }
    let scale: i64 = 10_i64.pow(FRACTION_DIGITS - read.precision);
    let half: i64 = scale / 2;
    Ok(match utc >= 0 {
        true => (utc + half) / scale * scale,
        false => -((-utc + half) / scale * scale),
    })
}

/// `make_interval(years, months, weeks, days, hours, mins, secs)`, refused when a field passes its range or the seconds are not finite.
pub(crate) fn make_interval(
    [years, months, weeks, days, hours, minutes]: [i64; 6],
    seconds: f64,
) -> Result<Interval, EngineError> {
    if !seconds.is_finite() {
        return Err(out_of_range("interval"));
    }
    let narrow = |count: i64| i32::try_from(count).map_err(|_| out_of_range("interval"));
    let [years, months, weeks, days] = [
        narrow(years)?,
        narrow(months)?,
        narrow(weeks)?,
        narrow(days)?,
    ];
    let months: i32 = years
        .checked_mul(narrow(MONTHS_PER_YEAR)?)
        .and_then(|in_months| in_months.checked_add(months))
        .ok_or_else(|| out_of_range("interval"))?;
    let days: i32 = weeks
        .checked_mul(DAYS_PER_WEEK)
        .and_then(|in_days| in_days.checked_add(days))
        .ok_or_else(|| out_of_range("interval"))?;
    let scaled: f64 = seconds * USECS_PER_SEC as f64;
    if scaled.is_infinite() {
        return Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "value out of range: overflow",
        ));
    }
    let scaled: f64 = scaled.round_ties_even();
    let clock: i64 = hours * USECS_PER_HOUR + minutes * USECS_PER_MINUTE;
    let micros: i64 =
        match (-9.223_372_036_854_775_8e18..9.223_372_036_854_775_8e18).contains(&scaled) {
            true => clock.checked_add(scaled as i64),
            false => None,
        }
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

/// `to_timestamp(seconds)`: the instant `seconds` after 1970-01-01 UTC, in microseconds from 2000-01-01; infinite for an infinite number, refused for NaN and outside the timestamps' range.
pub(crate) fn to_timestamp(seconds: f64) -> Result<i64, EngineError> {
    if seconds.is_nan() {
        return Err(overflow("timestamp cannot be NaN".to_owned()));
    }
    if seconds.is_infinite() {
        return Ok(match seconds < FLOAT_ZERO {
            true => i64::MIN,
            false => i64::MAX,
        });
    }
    let seconds_per_day: f64 = (USECS_PER_DAY / USECS_PER_SEC) as f64;
    let first: f64 = seconds_per_day * (-POSTGRES_EPOCH_JDATE - UNIX_EPOCH_DAYS) as f64;
    let end: f64 = seconds_per_day * (END_TIMESTAMP / USECS_PER_DAY - UNIX_EPOCH_DAYS) as f64;
    let refused = || overflow(format!("timestamp out of range: \"{}\"", g_text(seconds)));
    if seconds < first || seconds >= end {
        return Err(refused());
    }
    let shifted: f64 = seconds + UNIX_EPOCH_DAYS as f64 * seconds_per_day;
    let micros: i64 = (shifted * USECS_PER_SEC as f64).round_ties_even() as i64;
    match (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) {
        true => Ok(micros),
        false => Err(refused()),
    }
}
