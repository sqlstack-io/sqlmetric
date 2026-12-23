//! `date_trunc` over a `timestamp`, a `timestamptz` and an `interval`, as PostgreSQL 17's `timestamp_trunc`, `timestamptz_trunc` and `interval_trunc` compute it.

use crate::constants::{
    DAYS_PER_WEEK, INTERVAL_TYPE, MONTHS_PER_YEAR, TIMESTAMP_TYPE, TIMESTAMPTZ_TYPE, USECS_PER_DAY,
};
use crate::errors::EngineError;
use crate::eval::_helpers::temporal::arithmetic::{
    interval_infinity, out_of_range, timestamp_held, timestamp_infinity,
};
use crate::eval::_helpers::temporal::fields::{
    Clock, Fields, clock, clock_micros, fields, fields_micros,
};
use crate::eval::_helpers::temporal::units::{
    Unit, lower_units, truncation_unit, unit_not_recognized, unit_not_supported,
};
use crate::values::main::days_date::days_date;
use crate::values::main::local_micros::local_micros;
use crate::values::main::utc_micros::utc_micros;
use crate::values::models::{Interval, Zone};

/// Saturday, 2000-01-01's weekday, counted from Monday.
const SATURDAY_FROM_MONDAY: i64 = 5;

/// The units `date_trunc` zeroes the fields below, shortest first.
const SPANS: [Unit; 10] = [
    Unit::Second,
    Unit::Minute,
    Unit::Hour,
    Unit::Day,
    Unit::Month,
    Unit::Quarter,
    Unit::Year,
    Unit::Decade,
    Unit::Century,
    Unit::Millennium,
];

/// The fields of the local timestamp `micros` truncated to `unit`, with whether the unit is a day or longer, so a zone's offset is settled again; none for a unit PostgreSQL does not truncate a timestamp to.
fn truncated(unit: Unit, micros: i64) -> Option<(Fields, bool)> {
    let fields: Fields = fields(micros);
    let mut kept: Fields = fields;
    let year: i64 = fields.year;
    match unit {
        Unit::Microsecond => return Some((kept, false)),
        Unit::Millisecond => {
            kept.micros = fields.micros / 1000 * 1000;
            return Some((kept, false));
        }
        Unit::Week => {
            let days: i64 = micros.div_euclid(USECS_PER_DAY);
            let monday: i64 =
                days - (days + SATURDAY_FROM_MONDAY).rem_euclid(i64::from(DAYS_PER_WEEK));
            let (year, month, day) = days_date(monday);
            let midnight: Fields = Fields {
                year,
                month,
                day,
                hour: 0,
                minute: 0,
                second: 0,
                micros: 0,
            };
            return Some((midnight, true));
        }
        Unit::Millennium => {
            kept.year = match year > 0 {
                true => (year + 999) / 1000 * 1000 - 999,
                false => -((999 - (year - 1)) / 1000) * 1000 + 1,
            };
        }
        Unit::Century => {
            kept.year = match year > 0 {
                true => (year + 99) / 100 * 100 - 99,
                false => -((99 - (year - 1)) / 100) * 100 + 1,
            };
        }
        Unit::Decade => {
            kept.year = match year > 0 {
                true => year / 10 * 10,
                false => -((8 - (year - 1)) / 10) * 10,
            };
        }
        Unit::Year
        | Unit::Quarter
        | Unit::Month
        | Unit::Day
        | Unit::Hour
        | Unit::Minute
        | Unit::Second => {}
        _ => return None,
    }
    kept.micros = 0;
    if reaches(unit, Unit::Minute) {
        kept.second = 0;
    }
    if reaches(unit, Unit::Hour) {
        kept.minute = 0;
    }
    if reaches(unit, Unit::Day) {
        kept.hour = 0;
    }
    if reaches(unit, Unit::Month) {
        kept.day = 1;
    }
    if reaches(unit, Unit::Quarter) {
        kept.month = 3 * ((kept.month - 1) / 3) + 1;
    }
    if reaches(unit, Unit::Year) {
        kept.month = 1;
    }
    Some((kept, reaches(unit, Unit::Day)))
}

/// Whether `unit` is `floor` or a longer span, in `SPANS`' order; a unit outside it reaches none.
fn reaches(unit: Unit, floor: Unit) -> bool {
    let rank = |unit: Unit| SPANS.iter().position(|span| *span == unit);
    match (rank(unit), rank(floor)) {
        (Some(unit), Some(floor)) => unit >= floor,
        _ => false,
    }
}

/// The unit `units` names, refused as PostgreSQL refuses a name it does not know for `type_name`, with its lower-case form for later refusals.
fn unit_named(units: &str, type_name: &str) -> Result<(Unit, String), EngineError> {
    let lowunits: String = lower_units(units);
    match truncation_unit(&lowunits) {
        Some(unit) => Ok((unit, lowunits)),
        None => Err(unit_not_recognized(&lowunits, type_name)),
    }
}

/// `date_trunc(units, timestamp)`: an infinite timestamp as it is.
pub(crate) fn timestamp_trunc(units: &str, micros: i64) -> Result<i64, EngineError> {
    if timestamp_infinity(micros).is_some() {
        return Ok(micros);
    }
    let (unit, lowunits) = unit_named(units, TIMESTAMP_TYPE)?;
    let (kept, _) =
        truncated(unit, micros).ok_or_else(|| unit_not_supported(&lowunits, TIMESTAMP_TYPE))?;
    held(fields_micros(&kept))
}

/// `date_trunc(units, timestamptz)` in `zone`: the fields of its local time truncated, then moved back to UTC by the offset that local time had, or, for a day or longer, by the offset the zone gives the truncated local time.
pub(crate) fn timestamptz_trunc(units: &str, micros: i64, zone: Zone) -> Result<i64, EngineError> {
    if timestamp_infinity(micros).is_some() {
        return Ok(micros);
    }
    let (unit, lowunits) = unit_named(units, TIMESTAMPTZ_TYPE)?;
    let local: i64 = local_micros(micros, zone);
    let offset: i64 = local - micros;
    let (kept, settle_offset) =
        truncated(unit, local).ok_or_else(|| unit_not_supported(&lowunits, TIMESTAMPTZ_TYPE))?;
    let kept_micros: i128 = fields_micros(&kept);
    match settle_offset {
        true => {
            let kept_micros: i64 =
                i64::try_from(kept_micros).map_err(|_| out_of_range("timestamp"))?;
            timestamp_held(utc_micros(kept_micros, zone))
        }
        false => held(kept_micros - i128::from(offset)),
    }
}

/// `micros` as a timestamp, refused outside the type's range.
fn held(micros: i128) -> Result<i64, EngineError> {
    i64::try_from(micros)
        .map_err(|_| out_of_range("timestamp"))
        .and_then(timestamp_held)
}

/// `date_trunc(units, interval)`: its fields, as `interval2itm` takes them apart, zeroed below `units`; an infinite interval as it is.
pub(crate) fn interval_trunc(units: &str, interval: &Interval) -> Result<Interval, EngineError> {
    if interval_infinity(interval).is_some() {
        return Ok(*interval);
    }
    let (unit, lowunits) = unit_named(units, INTERVAL_TYPE)?;
    let months: i64 = i64::from(interval.months);
    let (mut year, mut month, mut day): (i64, i64, i64) = (
        months / MONTHS_PER_YEAR,
        months % MONTHS_PER_YEAR,
        i64::from(interval.days),
    );
    let mut clock: Clock = clock(interval.micros);
    match unit {
        Unit::Microsecond => return Ok(*interval),
        Unit::Millisecond => clock.micros = clock.micros / 1000 * 1000,
        unit if SPANS.contains(&unit) => {}
        _ => return Err(unit_not_supported(&lowunits, INTERVAL_TYPE)),
    }
    if reaches(unit, Unit::Millennium) {
        year = year / 1000 * 1000;
    }
    if reaches(unit, Unit::Century) {
        year = year / 100 * 100;
    }
    if reaches(unit, Unit::Decade) {
        year = year / 10 * 10;
    }
    if reaches(unit, Unit::Year) {
        month = 0;
    }
    if reaches(unit, Unit::Quarter) {
        month = 3 * (month / 3);
    }
    if reaches(unit, Unit::Month) {
        day = 0;
    }
    if reaches(unit, Unit::Day) {
        clock.hour = 0;
    }
    if reaches(unit, Unit::Hour) {
        clock.minute = 0;
    }
    if reaches(unit, Unit::Minute) {
        clock.second = 0;
    }
    if reaches(unit, Unit::Second) {
        clock.micros = 0;
    }
    Ok(Interval {
        months: i32::try_from(year * MONTHS_PER_YEAR + month).unwrap_or(interval.months),
        days: i32::try_from(day).unwrap_or(interval.days),
        micros: clock_micros(&clock),
    })
}
