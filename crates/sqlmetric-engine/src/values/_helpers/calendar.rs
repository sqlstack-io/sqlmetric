//! PostgreSQL 17's calendar: the Julian day of a proleptic Gregorian date and back, as its `date2j` and `j2date` compute them, and a date's days from 2000-01-01, which is how `date`, `timestamp` and `timestamptz` count.

use crate::constants::POSTGRES_EPOCH_JDATE;

/// The Julian day of `year`-`month`-`day`, where year 0 is 1 BC, as PostgreSQL's `date2j` computes it.
pub(crate) fn date_to_julian(year: i64, month: i64, day: i64) -> i64 {
    let (month, year): (i64, i64) = match month > 2 {
        true => (month + 1, year + 4800),
        false => (month + 13, year + 4799),
    };
    let century: i64 = year.div_euclid(100);
    let mut julian: i64 = year * 365 - 32167;
    julian += year.div_euclid(4) - century + century.div_euclid(4);
    julian + 7834 * month / 256 + day
}

/// The year, month and day of Julian day `julian`, where year 0 is 1 BC, as PostgreSQL's `j2date` computes them.
pub(crate) fn julian_to_date(julian: i64) -> (i64, i64, i64) {
    let mut julian: i64 = julian + 32044;
    let mut quad: i64 = julian.div_euclid(146_097);
    let extra: i64 = (julian - quad * 146_097) * 4 + 3;
    julian += 60 + quad * 3 + extra.div_euclid(146_097);
    quad = julian.div_euclid(1461);
    julian -= quad * 1461;
    let mut year: i64 = julian * 4 / 1461;
    julian = match year != 0 {
        true => (julian + 305) % 365,
        false => (julian + 306) % 366,
    } + 123;
    year += quad * 4;
    let quad: i64 = julian * 2141 / 65536;
    let day: i64 = julian - 7834 * quad / 256;
    let month: i64 = (quad + 10) % 12 + 1;
    (year - 4800, month, day)
}

/// The days from 2000-01-01 to `year`-`month`-`day`.
pub(crate) fn date_days(year: i64, month: i64, day: i64) -> i64 {
    date_to_julian(year, month, day) - POSTGRES_EPOCH_JDATE
}

/// The year, month and day `days` after 2000-01-01.
pub(crate) fn days_date(days: i64) -> (i64, i64, i64) {
    julian_to_date(days + POSTGRES_EPOCH_JDATE)
}

/// The days in `month` of `year`, where year 0 is 1 BC and a leap year.
pub(crate) fn month_days(year: i64, month: i64) -> i64 {
    let leap: bool =
        year.rem_euclid(4) == 0 && (year.rem_euclid(100) != 0 || year.rem_euclid(400) == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// `year`-`month`-`day` written as PostgreSQL's ISO DateStyle writes a date: the year with at least four digits, and ` BC` after a year before 1.
pub(crate) fn date_text(year: i64, month: i64, day: i64) -> String {
    match year > 0 {
        true => format!("{year:04}-{month:02}-{day:02}"),
        false => format!("{:04}-{month:02}-{day:02} BC", 1 - year),
    }
}
