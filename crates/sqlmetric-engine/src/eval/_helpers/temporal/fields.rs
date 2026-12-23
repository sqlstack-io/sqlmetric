//! A local timestamp's calendar and clock fields, as PostgreSQL's `timestamp2tm` breaks it down and `tm2timestamp` builds it back.

use crate::constants::{USECS_PER_DAY, USECS_PER_HOUR, USECS_PER_MINUTE, USECS_PER_SEC};
use crate::values::main::date_days::date_days;
use crate::values::main::days_date::days_date;

/// A timestamp's fields: the year (year 0 being 1 BC), month, day, hour, minute, second and microseconds.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Fields {
    pub(crate) year: i64,
    pub(crate) month: i64,
    pub(crate) day: i64,
    pub(crate) hour: i64,
    pub(crate) minute: i64,
    pub(crate) second: i64,
    pub(crate) micros: i64,
}

/// The fields of the local timestamp `micros` from 2000-01-01.
pub(crate) fn fields(micros: i64) -> Fields {
    let (year, month, day): (i64, i64, i64) = days_date(micros.div_euclid(USECS_PER_DAY));
    let clock: i64 = micros.rem_euclid(USECS_PER_DAY);
    Fields {
        year,
        month,
        day,
        hour: clock / USECS_PER_HOUR,
        minute: clock % USECS_PER_HOUR / USECS_PER_MINUTE,
        second: clock % USECS_PER_MINUTE / USECS_PER_SEC,
        micros: clock % USECS_PER_SEC,
    }
}

/// The local timestamp of `fields`, in microseconds from 2000-01-01, unchecked against the type's range.
pub(crate) fn fields_micros(fields: &Fields) -> i128 {
    i128::from(date_days(fields.year, fields.month, fields.day)) * i128::from(USECS_PER_DAY)
        + i128::from(
            fields.hour * USECS_PER_HOUR
                + fields.minute * USECS_PER_MINUTE
                + fields.second * USECS_PER_SEC
                + fields.micros,
        )
}

/// A clock's hours, minutes, seconds and microseconds, each with the sign of the whole, as `interval2itm` and `time2tm` take them apart.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    pub(crate) hour: i64,
    pub(crate) minute: i64,
    pub(crate) second: i64,
    pub(crate) micros: i64,
}

/// The clock of `micros`.
pub(crate) fn clock(micros: i64) -> Clock {
    Clock {
        hour: micros / USECS_PER_HOUR,
        minute: micros % USECS_PER_HOUR / USECS_PER_MINUTE,
        second: micros % USECS_PER_MINUTE / USECS_PER_SEC,
        micros: micros % USECS_PER_SEC,
    }
}

/// The microseconds of `clock`.
pub(crate) fn clock_micros(clock: &Clock) -> i64 {
    clock.hour * USECS_PER_HOUR
        + clock.minute * USECS_PER_MINUTE
        + clock.second * USECS_PER_SEC
        + clock.micros
}
