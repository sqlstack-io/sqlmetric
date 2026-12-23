//! Arithmetic on dates, times, timestamps and intervals, as PostgreSQL 17's `date_pli`, `timestamp_pl_interval`, `timestamp_mi`, `interval_mul` and their kin compute it, infinities included.

use std::cmp::Ordering;

use crate::bind::models::Op;
use crate::constants::{
    DATE_END_JULIAN, DATETIME_FIELD_OVERFLOW, DAYS_PER_MONTH, DIVISION_BY_ZERO, END_TIMESTAMP,
    FLOAT_ONE, FLOAT_ZERO, MIN_TIMESTAMP, MONTHS_PER_YEAR, POSTGRES_EPOCH_JDATE,
    SECS_PER_DAY_FLOAT, TS_PRECISION, USECS_PER_DAY, USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::floats::float;
use crate::eval::_helpers::numbers::integers::integer;
use crate::values::main::date_days::date_days;
use crate::values::main::days_date::days_date;
use crate::values::main::local_micros::local_micros;
use crate::values::main::month_days::month_days;
use crate::values::main::utc_micros::utc_micros;
use crate::values::models::{Interval, Session, Value, Zone};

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

/// `value` rounded as `TSROUND` rounds it, to a millionth.
fn ts_round(value: f64) -> f64 {
    (value * TS_PRECISION).round_ties_even() / TS_PRECISION
}

/// PostgreSQL's refusal of a result outside its type's range, `name` naming the type.
pub(crate) fn out_of_range(name: &str) -> EngineError {
    EngineError::new(DATETIME_FIELD_OVERFLOW, format!("{name} out of range"))
}

/// Whether `interval` is infinite, and which way: `Greater` for `infinity`, `Less` for `-infinity`.
pub(crate) fn interval_infinity(interval: &Interval) -> Option<Ordering> {
    match *interval {
        INTERVAL_INFINITY => Some(Ordering::Greater),
        INTERVAL_NEGATIVE_INFINITY => Some(Ordering::Less),
        _ => None,
    }
}

/// Whether a timestamp is infinite, and which way.
pub(crate) fn timestamp_infinity(micros: i64) -> Option<Ordering> {
    match micros {
        i64::MAX => Some(Ordering::Greater),
        i64::MIN => Some(Ordering::Less),
        _ => None,
    }
}

/// The infinite interval of `direction`.
fn infinite_interval(direction: Ordering) -> Interval {
    match direction {
        Ordering::Less => INTERVAL_NEGATIVE_INFINITY,
        _ => INTERVAL_INFINITY,
    }
}

/// The infinite timestamp of `direction`.
fn infinite_timestamp(direction: Ordering) -> i64 {
    match direction {
        Ordering::Less => i64::MIN,
        _ => i64::MAX,
    }
}

/// An interval's ordering key, as PostgreSQL's `interval_cmp_value` builds it: months of 30 days and days of 24 hours, in microseconds.
pub(crate) fn interval_span(interval: &Interval) -> i128 {
    i128::from(interval.micros)
        + (i128::from(interval.days) + i128::from(interval.months) * i128::from(DAYS_PER_MONTH))
            * i128::from(USECS_PER_DAY)
}

/// `interval` negated, as `interval_um` negates it.
pub(crate) fn interval_negate(interval: &Interval) -> Result<Interval, EngineError> {
    if let Some(direction) = interval_infinity(interval) {
        return Ok(infinite_interval(direction.reverse()));
    }
    let negated: Option<Interval> = (|| {
        Some(Interval {
            months: interval.months.checked_neg()?,
            days: interval.days.checked_neg()?,
            micros: interval.micros.checked_neg()?,
        })
    })();
    negated
        .filter(|negated| interval_infinity(negated).is_none())
        .ok_or_else(|| out_of_range("interval"))
}

/// `left + right`, field by field, as `interval_pl` adds them: an infinite one wins, and opposite infinities are refused.
fn interval_add(left: &Interval, right: &Interval) -> Result<Interval, EngineError> {
    match (interval_infinity(left), interval_infinity(right)) {
        (Some(left), Some(right)) if left != right => return Err(out_of_range("interval")),
        (Some(direction), _) | (_, Some(direction)) => return Ok(infinite_interval(direction)),
        _ => {}
    }
    let sum: Option<Interval> = (|| {
        Some(Interval {
            months: left.months.checked_add(right.months)?,
            days: left.days.checked_add(right.days)?,
            micros: left.micros.checked_add(right.micros)?,
        })
    })();
    sum.filter(|sum| interval_infinity(sum).is_none())
        .ok_or_else(|| out_of_range("interval"))
}

/// `interval` times `factor`, or divided by it when `divide`, as `interval_mul` and `interval_div` compute it: each field scaled and truncated, the fractions of months carried into days and of days into microseconds, rounded to the microsecond.
fn interval_scale(interval: &Interval, factor: f64, divide: bool) -> Result<Interval, EngineError> {
    if divide && factor == FLOAT_ZERO {
        return Err(EngineError::new(DIVISION_BY_ZERO, "division by zero"));
    }
    if factor.is_nan() {
        return Err(out_of_range("interval"));
    }
    let scale = |value: f64| match divide {
        true => value / factor,
        false => value * factor,
    };
    if let Some(direction) = interval_infinity(interval) {
        return match scale(FLOAT_ONE).partial_cmp(&FLOAT_ZERO) {
            Some(Ordering::Greater) => Ok(infinite_interval(direction)),
            Some(Ordering::Less) => Ok(infinite_interval(direction.reverse())),
            _ => Err(out_of_range("interval")),
        };
    }
    if scale(FLOAT_ONE).is_infinite() {
        let sign: Ordering = interval_span(interval).cmp(&0);
        return match (sign, scale(FLOAT_ONE) > FLOAT_ZERO) {
            (Ordering::Equal, _) => Err(out_of_range("interval")),
            (sign, true) => Ok(infinite_interval(sign)),
            (sign, false) => Ok(infinite_interval(sign.reverse())),
        };
    }
    let fits = |value: f64| {
        value.is_finite() && value >= f64::from(i32::MIN) && value <= f64::from(i32::MAX)
    };
    let months: f64 = scale(f64::from(interval.months));
    let days: f64 = scale(f64::from(interval.days));
    if !fits(months) || !fits(days) {
        return Err(out_of_range("interval"));
    }
    let (whole_months, mut whole_days): (i32, i32) = (months as i32, days as i32);
    let month_days: f64 = ts_round((months - f64::from(whole_months)) * DAYS_PER_MONTH as f64);
    let mut seconds: f64 = ts_round(
        (days - f64::from(whole_days) + month_days - f64::from(month_days as i32))
            * SECS_PER_DAY_FLOAT,
    );
    if seconds.abs() >= SECS_PER_DAY_FLOAT {
        let carried: i32 = (seconds / SECS_PER_DAY_FLOAT) as i32;
        whole_days = whole_days
            .checked_add(carried)
            .ok_or_else(|| out_of_range("interval"))?;
        seconds -= f64::from(carried) * SECS_PER_DAY_FLOAT;
    }
    whole_days = whole_days
        .checked_add(month_days as i32)
        .ok_or_else(|| out_of_range("interval"))?;
    let micros: f64 =
        (scale(interval.micros as f64) + seconds * USECS_PER_SEC as f64).round_ties_even();
    if !micros.is_finite() || micros < i64::MIN as f64 || micros >= i64::MAX as f64 {
        return Err(out_of_range("interval"));
    }
    let result: Interval = Interval {
        months: whole_months,
        days: whole_days,
        micros: micros as i64,
    };
    match interval_infinity(&result) {
        Some(_) => Err(out_of_range("interval")),
        None => Ok(result),
    }
}

/// `micros` checked to be a finite timestamp in range.
pub(crate) fn timestamp_held(micros: i64) -> Result<i64, EngineError> {
    match (MIN_TIMESTAMP..END_TIMESTAMP).contains(&micros) {
        true => Ok(micros),
        false => Err(out_of_range("timestamp")),
    }
}

/// The local timestamp `micros` plus `interval`'s months and days as `timestamp_pl_interval` adds them to its calendar fields, the day clamped to the new month's last, then its microseconds; in `zone` the fields are the local time's, and the result is moved back to UTC.
fn timestamp_plus(
    micros: i64,
    interval: &Interval,
    zone: Option<Zone>,
) -> Result<i64, EngineError> {
    match (timestamp_infinity(micros), interval_infinity(interval)) {
        (Some(left), Some(right)) if left != right => return Err(out_of_range("timestamp")),
        (Some(_), _) => return Ok(micros),
        (None, Some(direction)) => return Ok(infinite_timestamp(direction)),
        _ => {}
    }
    let mut micros: i64 = micros;
    let to_local = |micros: i64| match zone {
        Some(zone) => local_micros(micros, zone),
        None => micros,
    };
    let from_local = |micros: i64| match zone {
        Some(zone) => utc_micros(micros, zone),
        None => micros,
    };
    if interval.months != 0 {
        let local: i64 = to_local(micros);
        let (year, month, day) = days_date(local.div_euclid(USECS_PER_DAY));
        let months: i64 = year * MONTHS_PER_YEAR + (month - 1) + i64::from(interval.months);
        let (year, month) = (
            months.div_euclid(MONTHS_PER_YEAR),
            months.rem_euclid(MONTHS_PER_YEAR) + 1,
        );
        let day: i64 = day.min(month_days(year, month));
        let julian: i64 = date_days(year, month, day) + POSTGRES_EPOCH_JDATE;
        if !(0..DATE_END_JULIAN).contains(&julian) {
            return Err(out_of_range("timestamp"));
        }
        let moved: i64 = date_days(year, month, day)
            .checked_mul(USECS_PER_DAY)
            .and_then(|start| start.checked_add(local.rem_euclid(USECS_PER_DAY)))
            .ok_or_else(|| out_of_range("timestamp"))?;
        micros = timestamp_held(from_local(timestamp_held(moved)?))?;
    }
    if interval.days != 0 {
        let local: i64 = to_local(micros);
        let moved: i64 = local
            .checked_add(
                i64::from(interval.days)
                    .checked_mul(USECS_PER_DAY)
                    .ok_or_else(|| out_of_range("timestamp"))?,
            )
            .ok_or_else(|| out_of_range("timestamp"))?;
        micros = timestamp_held(from_local(timestamp_held(moved)?))?;
    }
    micros
        .checked_add(interval.micros)
        .ok_or_else(|| out_of_range("timestamp"))
        .and_then(timestamp_held)
}

/// `left - right` of two timestamps as an interval of days and microseconds, as `timestamp_mi` answers it through `interval_justify_hours`; infinite timestamps give an infinite interval, and equal infinities are refused.
fn timestamp_difference(left: i64, right: i64) -> Result<Interval, EngineError> {
    match (timestamp_infinity(left), timestamp_infinity(right)) {
        (Some(left), Some(right)) if left == right => return Err(out_of_range("interval")),
        (Some(direction), _) => return Ok(infinite_interval(direction)),
        (None, Some(direction)) => return Ok(infinite_interval(direction.reverse())),
        _ => {}
    }
    let difference: i64 = left
        .checked_sub(right)
        .ok_or_else(|| out_of_range("interval"))?;
    let mut days: i64 = difference / USECS_PER_DAY;
    let mut micros: i64 = difference - days * USECS_PER_DAY;
    if days > 0 && micros < 0 {
        micros += USECS_PER_DAY;
        days -= 1;
    } else if days < 0 && micros > 0 {
        micros -= USECS_PER_DAY;
        days += 1;
    }
    Ok(Interval {
        months: 0,
        days: i32::try_from(days).map_err(|_| out_of_range("interval"))?,
        micros,
    })
}

/// The timestamp of a date's midnight, refused outside the timestamps' range.
pub(crate) fn date_timestamp(days: i32) -> Result<i64, EngineError> {
    match days {
        i32::MAX => Ok(i64::MAX),
        i32::MIN => Ok(i64::MIN),
        days => i64::from(days)
            .checked_mul(USECS_PER_DAY)
            .ok_or_else(|| out_of_range("timestamp"))
            .and_then(timestamp_held)
            .map_err(|_| {
                EngineError::new(DATETIME_FIELD_OVERFLOW, "date out of range for timestamp")
            }),
    }
}

/// `days` plus `added` days, as `date_pli` adds them: an infinite date stays, and a date past the type's range is refused.
fn date_plus(days: i32, added: i64) -> Result<Value, EngineError> {
    if days == i32::MAX || days == i32::MIN {
        return Ok(Value::Date(days));
    }
    let moved: i64 = i64::from(days) + added;
    match (0..DATE_END_JULIAN).contains(&(moved + POSTGRES_EPOCH_JDATE)) {
        true => Ok(Value::Date(i32::try_from(moved).unwrap_or_default())),
        false => Err(out_of_range("date")),
    }
}

/// A date or timestamp as a point on one line, as PostgreSQL's cross-type comparisons place it: a date at its midnight and a `timestamp` in the session's zone when the other side is a `timestamptz`, neither range-checked, and infinities at the ends.
fn instant(value: &Value, zoned: bool, zone: Zone) -> Option<i128> {
    let local = |micros: i128| -> i128 {
        match zoned {
            true => {
                let clamped: i64 = i64::try_from(micros).unwrap_or(match micros < 0 {
                    true => MIN_TIMESTAMP,
                    false => END_TIMESTAMP,
                });
                micros - i128::from(clamped - utc_micros(clamped, zone))
            }
            false => micros,
        }
    };
    Some(match value {
        Value::Date(i32::MAX) | Value::Timestamp(i64::MAX) | Value::TimestampTz(i64::MAX) => {
            i128::MAX
        }
        Value::Date(i32::MIN) | Value::Timestamp(i64::MIN) | Value::TimestampTz(i64::MIN) => {
            i128::MIN
        }
        Value::Date(days) => local(i128::from(*days) * i128::from(USECS_PER_DAY)),
        Value::Timestamp(micros) => local(i128::from(*micros)),
        Value::TimestampTz(micros) => i128::from(*micros),
        _ => return None,
    })
}

/// The order of a date, `timestamp` or `timestamptz` and a value of another of these types, as PostgreSQL's cross-type comparison operators order them without casting; none for values of one type or of other types.
pub(crate) fn temporal_order(left: &Value, right: &Value, session: &Session) -> Option<Ordering> {
    if std::mem::discriminant(left) == std::mem::discriminant(right) {
        return None;
    }
    let zoned: bool =
        matches!(left, Value::TimestampTz(_)) || matches!(right, Value::TimestampTz(_));
    let zone: Zone = session.time_zone.unwrap_or(Zone::Fixed(0));
    Some(instant(left, zoned, zone)?.cmp(&instant(right, zoned, zone)?))
}

/// `op` over two values at least one of which is a date, time, timestamp or interval, none when it is not such a call.
pub(crate) fn temporal_call(
    op: Op,
    args: &[Value],
    session: &Session,
) -> Option<Result<Value, EngineError>> {
    let zone: Option<Zone> = Some(session.time_zone.unwrap_or(Zone::Fixed(0)));
    let negated = |interval: &Interval| interval_negate(interval);
    let result: Result<Value, EngineError> = match (op, args) {
        (Op::Negate, [Value::Interval(interval)]) => negated(interval).map(Value::Interval),
        (Op::Identity, [value]) => Ok(value.clone()),
        (Op::Add, [Value::Date(days), other]) | (Op::Add, [other, Value::Date(days)])
            if integer(other).is_some() =>
        {
            date_plus(*days, integer(other).unwrap_or_default())
        }
        (Op::Subtract, [Value::Date(days), other]) if integer(other).is_some() => {
            date_plus(*days, -integer(other).unwrap_or_default())
        }
        (Op::Subtract, [Value::Date(left), Value::Date(right)]) => {
            match [*left, *right]
                .iter()
                .any(|days| *days == i32::MAX || *days == i32::MIN)
            {
                true => Err(EngineError::new(
                    DATETIME_FIELD_OVERFLOW,
                    "cannot subtract infinite dates",
                )),
                false => Ok(Value::Int4(left - right)),
            }
        }
        (Op::Add, [Value::Date(days), Value::Interval(interval)])
        | (Op::Add, [Value::Interval(interval), Value::Date(days)]) => date_timestamp(*days)
            .and_then(|micros| timestamp_plus(micros, interval, None))
            .map(Value::Timestamp),
        (Op::Subtract, [Value::Date(days), Value::Interval(interval)]) => date_timestamp(*days)
            .and_then(|micros| {
                negated(interval).and_then(|interval| timestamp_plus(micros, &interval, None))
            })
            .map(Value::Timestamp),
        (Op::Add, [Value::Date(days), Value::Time(time)])
        | (Op::Add, [Value::Time(time), Value::Date(days)]) => match *days {
            i32::MAX | i32::MIN => date_timestamp(*days).map(Value::Timestamp),
            days => i64::from(days)
                .checked_mul(USECS_PER_DAY)
                .and_then(|midnight| midnight.checked_add(*time))
                .ok_or_else(|| out_of_range("timestamp"))
                .and_then(timestamp_held)
                .map(Value::Timestamp),
        },
        (Op::Add, [Value::Timestamp(micros), Value::Interval(interval)])
        | (Op::Add, [Value::Interval(interval), Value::Timestamp(micros)]) => {
            timestamp_plus(*micros, interval, None).map(Value::Timestamp)
        }
        (Op::Subtract, [Value::Timestamp(micros), Value::Interval(interval)]) => negated(interval)
            .and_then(|interval| timestamp_plus(*micros, &interval, None))
            .map(Value::Timestamp),
        (Op::Add, [Value::TimestampTz(micros), Value::Interval(interval)])
        | (Op::Add, [Value::Interval(interval), Value::TimestampTz(micros)]) => {
            timestamp_plus(*micros, interval, zone).map(Value::TimestampTz)
        }
        (Op::Subtract, [Value::TimestampTz(micros), Value::Interval(interval)]) => {
            negated(interval)
                .and_then(|interval| timestamp_plus(*micros, &interval, zone))
                .map(Value::TimestampTz)
        }
        (Op::Subtract, [Value::Timestamp(left), Value::Timestamp(right)])
        | (Op::Subtract, [Value::TimestampTz(left), Value::TimestampTz(right)]) => {
            timestamp_difference(*left, *right).map(Value::Interval)
        }
        (Op::Add, [Value::Time(_), Value::Interval(interval)])
        | (Op::Add, [Value::Interval(interval), Value::Time(_)])
            if interval_infinity(interval).is_some() =>
        {
            Err(EngineError::new(
                DATETIME_FIELD_OVERFLOW,
                "cannot add infinite interval to time",
            ))
        }
        (Op::Subtract, [Value::Time(_), Value::Interval(interval)])
            if interval_infinity(interval).is_some() =>
        {
            Err(EngineError::new(
                DATETIME_FIELD_OVERFLOW,
                "cannot subtract infinite interval from time",
            ))
        }
        (Op::Add, [Value::Time(time), Value::Interval(interval)])
        | (Op::Add, [Value::Interval(interval), Value::Time(time)]) => Ok(Value::Time(
            (time + interval.micros % USECS_PER_DAY).rem_euclid(USECS_PER_DAY),
        )),
        (Op::Subtract, [Value::Time(time), Value::Interval(interval)]) => Ok(Value::Time(
            (time - interval.micros % USECS_PER_DAY).rem_euclid(USECS_PER_DAY),
        )),
        (Op::Subtract, [Value::Time(left), Value::Time(right)]) => Ok(Value::Interval(Interval {
            months: 0,
            days: 0,
            micros: left - right,
        })),
        (Op::Add, [Value::Interval(left), Value::Interval(right)]) => {
            interval_add(left, right).map(Value::Interval)
        }
        (Op::Subtract, [Value::Interval(left), Value::Interval(right)]) => {
            match (interval_infinity(left), interval_infinity(right)) {
                (Some(left), Some(right)) if left == right => Err(out_of_range("interval")),
                _ => negated(right)
                    .and_then(|right| interval_add(left, &right))
                    .map(Value::Interval),
            }
        }
        (Op::Multiply, [Value::Interval(interval), factor])
        | (Op::Multiply, [factor, Value::Interval(interval)]) => {
            interval_scale(interval, float(factor).unwrap_or_default(), false).map(Value::Interval)
        }
        (Op::Divide, [Value::Interval(interval), factor]) => {
            interval_scale(interval, float(factor).unwrap_or_default(), true).map(Value::Interval)
        }
        _ => return None,
    };
    Some(result)
}
