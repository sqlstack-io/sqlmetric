//! `extract`, as a `numeric`, and `date_part`, as a `float8`, of a date, time, timestamp, `timestamptz` or interval, as PostgreSQL 17's `extract_date`, `time_part_common`, `timestamp_part_common`, `timestamptz_part_common` and `interval_part_common` compute them.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::constants::{
    DATE_TYPE, DAYS_PER_WEEK, INTERVAL_TYPE, MONTHS_PER_YEAR, POSTGRES_EPOCH_JDATE, SECS_PER_HOUR,
    SECS_PER_MINUTE, TIME_TYPE, TIMESTAMP_TYPE, TIMESTAMPTZ_TYPE, UNIX_EPOCH_DAYS, USECS_PER_DAY,
    USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::numeric_arithmetic::{
    numeric_add, numeric_divide, numeric_round,
};
use crate::eval::_helpers::temporal::arithmetic::{
    date_timestamp, interval_infinity, timestamp_infinity,
};
use crate::eval::_helpers::temporal::fields::{Clock, Fields, clock, fields};
use crate::eval::_helpers::temporal::units::{
    Unit, field_unit, lower_units, unit_not_recognized, unit_not_supported,
};
use crate::values::main::date_days::date_days;
use crate::values::main::days_date::days_date;
use crate::values::main::iso_week::iso_week;
use crate::values::main::local_micros::local_micros;
use crate::values::models::{Interval, Numeric, Value, Zone};

/// The days PostgreSQL counts in a year when it takes an interval's epoch, times 4 so they stay whole.
const QUARTER_DAYS_PER_YEAR: i64 = 1461;

/// A part, as `extract` answers it when `exact`, else as `date_part` does.
struct Answer {
    exact: bool,
}

impl Answer {
    /// A whole number.
    fn whole(&self, value: i64) -> Value {
        match self.exact {
            true => Value::Numeric(Numeric::Finite {
                digits: BigInt::from(value),
                scale: 0,
            }),
            false => Value::Float8(value as f64),
        }
    }

    /// `digits` over ten to `scale`, exactly, or `float` for `date_part`.
    fn scaled(&self, digits: i128, scale: u32, float: f64) -> Value {
        match self.exact {
            true => Value::Numeric(Numeric::Finite {
                digits: BigInt::from(digits),
                scale,
            }),
            false => Value::Float8(float),
        }
    }

    /// An infinite part, `Less` for `-Infinity`.
    fn infinite(&self, direction: Ordering) -> Value {
        match (self.exact, direction) {
            (true, Ordering::Less) => Value::Numeric(Numeric::NegativeInfinity),
            (true, _) => Value::Numeric(Numeric::PositiveInfinity),
            (false, Ordering::Less) => Value::Float8(f64::NEG_INFINITY),
            (false, _) => Value::Float8(f64::INFINITY),
        }
    }
}

/// The unit `units` names, with its lower-case form, none when PostgreSQL does not know it.
fn unit_of(units: &str) -> (Option<Unit>, String) {
    let lowunits: String = lower_units(units);
    (field_unit(&lowunits), lowunits)
}

/// The Julian day of `year`-`month`-`day`.
fn julian_day(year: i64, month: i64, day: i64) -> i64 {
    date_days(year, month, day) + POSTGRES_EPOCH_JDATE
}

/// The day of the week of Julian day `julian`, from 0 for Sunday, as PostgreSQL's `j2day` counts it.
fn julian_weekday(julian: i64) -> i64 {
    (julian + 1).rem_euclid(i64::from(DAYS_PER_WEEK))
}

/// `year` as PostgreSQL numbers years in a part: no year 0, 1 BC being -1.
fn signed_year(year: i64) -> i64 {
    match year > 0 {
        true => year,
        false => year - 1,
    }
}

/// The part `unit` of a date or timestamp's `fields`, for the units both answer alike; none for the others.
fn calendar_part(unit: Unit, fields: &Fields, answer: &Answer) -> Option<Value> {
    let (year, month, day) = (fields.year, fields.month, fields.day);
    let julian: i64 = julian_day(year, month, day);
    let whole: i64 = match unit {
        Unit::Day => day,
        Unit::Month => month,
        Unit::Quarter => (month - 1) / 3 + 1,
        Unit::Week => iso_week(year, month, day).0,
        Unit::Year => signed_year(year),
        Unit::Decade => match year >= 0 {
            true => year / 10,
            false => -((8 - (year - 1)) / 10),
        },
        Unit::Century => match year > 0 {
            true => (year + 99) / 100,
            false => -((99 - (year - 1)) / 100),
        },
        Unit::Millennium => match year > 0 {
            true => (year + 999) / 1000,
            false => -((999 - (year - 1)) / 1000),
        },
        Unit::IsoYear => signed_year(iso_week(year, month, day).1),
        Unit::DayOfWeek => julian_weekday(julian),
        Unit::IsoDayOfWeek => match julian_weekday(julian) {
            0 => 7,
            weekday => weekday,
        },
        Unit::DayOfYear => julian - julian_day(year, 1, 1) + 1,
        _ => return None,
    };
    Some(answer.whole(whole))
}

/// The part `unit` of `clock`: its microseconds, milliseconds or seconds past the minute, its minute or its hour; none for other units.
fn clock_part(unit: Unit, clock: &Clock, answer: &Answer) -> Option<Value> {
    let (seconds, micros): (i64, i64) = (clock.second, clock.micros);
    let in_minute: i64 = seconds * USECS_PER_SEC + micros;
    match unit {
        Unit::Microsecond => Some(answer.whole(in_minute)),
        Unit::Millisecond => Some(answer.scaled(
            i128::from(in_minute),
            3,
            seconds as f64 * 1000.0 + micros as f64 / 1000.0,
        )),
        Unit::Second => Some(answer.scaled(
            i128::from(in_minute),
            6,
            seconds as f64 + micros as f64 / 1_000_000.0,
        )),
        Unit::Minute => Some(answer.whole(clock.minute)),
        Unit::Hour => Some(answer.whole(clock.hour)),
        _ => None,
    }
}

/// The seconds of the timestamp `micros` since 1970-01-01, as `epoch` answers them. From the timestamp whose microseconds since 1970 reach the 64-bit maximum, PostgreSQL divides as `numeric_div` does, at its own display scale, then rounds to 6 places, and the float subtracts in floating point.
fn epoch(micros: i64, answer: &Answer) -> Value {
    let unix: i64 = UNIX_EPOCH_DAYS * USECS_PER_DAY;
    let since: i128 = i128::from(micros) - i128::from(unix);
    match micros.checked_sub(unix).filter(|fits| *fits < i64::MAX) {
        Some(fits) => answer.scaled(since, 6, fits as f64 / 1_000_000.0),
        None if answer.exact => {
            let whole = |digits: i128| Numeric::Finite {
                digits: BigInt::from(digits),
                scale: 0,
            };
            match numeric_divide(&whole(since), &whole(i128::from(USECS_PER_SEC))) {
                Ok(quotient) => Value::Numeric(numeric_round(&quotient, 6)),
                Err(_) => answer.scaled(since, 6, 0.0),
            }
        }
        None => answer.scaled(since, 6, (micros as f64 - unix as f64) / 1_000_000.0),
    }
}

/// Whether an infinite timestamp's part `unit` grows with it, so it is infinite too, rather than NULL; refused for units no timestamp has.
fn grows(unit: Option<Unit>, lowunits: &str, type_name: &str) -> Result<bool, EngineError> {
    match unit {
        None => Err(unit_not_recognized(lowunits, type_name)),
        Some(
            Unit::Microsecond
            | Unit::Millisecond
            | Unit::Second
            | Unit::Minute
            | Unit::Hour
            | Unit::Day
            | Unit::Month
            | Unit::Quarter
            | Unit::Week
            | Unit::DayOfWeek
            | Unit::IsoDayOfWeek
            | Unit::DayOfYear
            | Unit::TimeZone
            | Unit::TimeZoneHour
            | Unit::TimeZoneMinute,
        ) => Ok(false),
        Some(
            Unit::Year
            | Unit::Decade
            | Unit::Century
            | Unit::Millennium
            | Unit::Julian
            | Unit::IsoYear
            | Unit::Epoch,
        ) => Ok(true),
        Some(Unit::OtherReserved) => Err(unit_not_supported(lowunits, type_name)),
    }
}

/// The part `units` of the timestamp `micros`, a `timestamptz` read in `zone` when given.
pub(crate) fn timestamp_part(
    units: &str,
    micros: i64,
    zone: Option<Zone>,
    exact: bool,
) -> Result<Value, EngineError> {
    let answer: Answer = Answer { exact };
    let type_name: &str = match zone {
        Some(_) => TIMESTAMPTZ_TYPE,
        None => TIMESTAMP_TYPE,
    };
    let (unit, lowunits) = unit_of(units);
    if let Some(direction) = timestamp_infinity(micros) {
        return Ok(match grows(unit, &lowunits, type_name)? {
            true => answer.infinite(direction),
            false => Value::Null,
        });
    }
    let unit: Unit = unit.ok_or_else(|| unit_not_recognized(&lowunits, type_name))?;
    if unit == Unit::Epoch {
        return Ok(epoch(micros, &answer));
    }
    let local: i64 = zone.map_or(micros, |zone| local_micros(micros, zone));
    let offset: i64 = (local - micros) / USECS_PER_SEC;
    let fields: Fields = fields(local);
    let clock: Clock = Clock {
        hour: fields.hour,
        minute: fields.minute,
        second: fields.second,
        micros: fields.micros,
    };
    let refused = || unit_not_supported(&lowunits, type_name);
    match (unit, zone) {
        (Unit::TimeZone, Some(_)) => Ok(answer.whole(offset)),
        (Unit::TimeZoneHour, Some(_)) => Ok(answer.whole(offset / SECS_PER_HOUR)),
        (Unit::TimeZoneMinute, Some(_)) => {
            Ok(answer.whole(offset / SECS_PER_MINUTE % SECS_PER_MINUTE))
        }
        (Unit::Julian, _) => Ok(julian(&fields, local, &answer)?),
        _ => clock_part(unit, &clock, &answer)
            .or_else(|| calendar_part(unit, &fields, &answer))
            .ok_or_else(refused),
    }
}

/// The Julian day of a timestamp, with the fraction of its day passed.
fn julian(fields: &Fields, local: i64, answer: &Answer) -> Result<Value, EngineError> {
    let day: i64 = julian_day(fields.year, fields.month, fields.day);
    let clock: i64 = local.rem_euclid(USECS_PER_DAY);
    if !answer.exact {
        let seconds: f64 = ((fields.hour * 60 + fields.minute) * 60 + fields.second) as f64
            + fields.micros as f64 / 1_000_000.0;
        return Ok(Value::Float8(day as f64 + seconds / 86_400.0));
    }
    let whole = |value: i64| Numeric::Finite {
        digits: BigInt::from(value),
        scale: 0,
    };
    let fraction: Numeric = numeric_divide(&whole(clock), &whole(USECS_PER_DAY))?;
    Ok(Value::Numeric(numeric_add(&whole(day), &fraction)))
}

/// `extract(units FROM date)`, a `numeric`.
pub(crate) fn date_part_of_date(units: &str, days: i32) -> Result<Value, EngineError> {
    let answer: Answer = Answer { exact: true };
    let (unit, lowunits) = unit_of(units);
    if days == i32::MAX || days == i32::MIN {
        let direction: Ordering = match days {
            i32::MIN => Ordering::Less,
            _ => Ordering::Greater,
        };
        return match unit {
            Some(
                Unit::Day
                | Unit::Month
                | Unit::Quarter
                | Unit::Week
                | Unit::DayOfWeek
                | Unit::IsoDayOfWeek
                | Unit::DayOfYear,
            ) => Ok(Value::Null),
            Some(
                Unit::Year
                | Unit::Decade
                | Unit::Century
                | Unit::Millennium
                | Unit::Julian
                | Unit::IsoYear
                | Unit::Epoch,
            ) => Ok(answer.infinite(direction)),
            Some(_) => Err(unit_not_supported(&lowunits, DATE_TYPE)),
            None => Err(unit_not_recognized(&lowunits, DATE_TYPE)),
        };
    }
    let unit: Unit = unit.ok_or_else(|| unit_not_recognized(&lowunits, DATE_TYPE))?;
    let julian: i64 = i64::from(days) + POSTGRES_EPOCH_JDATE;
    let (year, month, day) = days_date(i64::from(days));
    let fields: Fields = Fields {
        year,
        month,
        day,
        hour: 0,
        minute: 0,
        second: 0,
        micros: 0,
    };
    match unit {
        Unit::Julian => Ok(answer.whole(julian)),
        Unit::Epoch => {
            Ok(answer.whole((i64::from(days) - UNIX_EPOCH_DAYS) * (USECS_PER_DAY / USECS_PER_SEC)))
        }
        _ => calendar_part(unit, &fields, &answer)
            .ok_or_else(|| unit_not_supported(&lowunits, DATE_TYPE)),
    }
}

/// `date_part(units, date)`: the part of the date's midnight as a `timestamp`.
pub(crate) fn date_part_of_midnight(units: &str, days: i32) -> Result<Value, EngineError> {
    timestamp_part(units, date_timestamp(days)?, None, false)
}

/// The part `units` of the time of day `micros`.
pub(crate) fn time_part(units: &str, micros: i64, exact: bool) -> Result<Value, EngineError> {
    let answer: Answer = Answer { exact };
    let (unit, lowunits) = unit_of(units);
    let clock: Clock = clock(micros);
    match unit {
        Some(Unit::Epoch) => Ok(answer.scaled(i128::from(micros), 6, micros as f64 / 1_000_000.0)),
        Some(Unit::OtherReserved) | None => Err(unit_not_recognized(&lowunits, TIME_TYPE)),
        Some(unit) => clock_part(unit, &clock, &answer)
            .ok_or_else(|| unit_not_supported(&lowunits, TIME_TYPE)),
    }
}

/// The part `units` of `interval`, its fields taken apart as `interval2itm` takes them.
pub(crate) fn interval_part(
    units: &str,
    interval: &Interval,
    exact: bool,
) -> Result<Value, EngineError> {
    let answer: Answer = Answer { exact };
    let (unit, lowunits) = unit_of(units);
    if let Some(direction) = interval_infinity(interval) {
        return match unit {
            None => Err(unit_not_recognized(&lowunits, INTERVAL_TYPE)),
            Some(
                Unit::Microsecond
                | Unit::Millisecond
                | Unit::Second
                | Unit::Minute
                | Unit::Month
                | Unit::Quarter,
            ) => Ok(Value::Null),
            Some(
                Unit::Hour
                | Unit::Day
                | Unit::Year
                | Unit::Decade
                | Unit::Century
                | Unit::Millennium
                | Unit::Epoch,
            ) => Ok(answer.infinite(direction)),
            Some(_) => Err(unit_not_supported(&lowunits, INTERVAL_TYPE)),
        };
    }
    let months: i64 = i64::from(interval.months);
    let (year, month) = (months / MONTHS_PER_YEAR, months % MONTHS_PER_YEAR);
    let micros: i64 = interval.micros;
    let clock: Clock = clock(micros);
    let refused = || unit_not_supported(&lowunits, INTERVAL_TYPE);
    match unit {
        Some(Unit::Epoch) => Ok(interval_epoch(interval, &answer)),
        Some(Unit::OtherReserved) | None => Err(unit_not_recognized(&lowunits, INTERVAL_TYPE)),
        Some(Unit::Day) => Ok(answer.whole(i64::from(interval.days))),
        Some(Unit::Month) => Ok(answer.whole(month)),
        Some(Unit::Quarter) => Ok(answer.whole(month / 3 + 1)),
        Some(Unit::Year) => Ok(answer.whole(year)),
        Some(Unit::Decade) => Ok(answer.whole(year / 10)),
        Some(Unit::Century) => Ok(answer.whole(year / 100)),
        Some(Unit::Millennium) => Ok(answer.whole(year / 1000)),
        Some(unit) => clock_part(unit, &clock, &answer).ok_or_else(refused),
    }
}

/// An interval's seconds, its years taken as 365.25 days, its other months as 30 days and its days as 24 hours.
fn interval_epoch(interval: &Interval, answer: &Answer) -> Value {
    let months: i64 = i64::from(interval.months);
    let seconds_per_day: i64 = USECS_PER_DAY / USECS_PER_SEC;
    let day_month_seconds: i128 = (i128::from(QUARTER_DAYS_PER_YEAR) * i128::from(months / 12)
        + i128::from(4 * 30) * i128::from(months % 12)
        + 4 * i128::from(interval.days))
        * i128::from(seconds_per_day / 4);
    let float: f64 = interval.micros as f64 / 1_000_000.0
        + (365.25 * seconds_per_day as f64) * (months / 12) as f64
        + (30.0 * seconds_per_day as f64) * (months % 12) as f64
        + seconds_per_day as f64 * f64::from(interval.days);
    answer.scaled(
        day_month_seconds * 1_000_000 + i128::from(interval.micros),
        6,
        float,
    )
}
