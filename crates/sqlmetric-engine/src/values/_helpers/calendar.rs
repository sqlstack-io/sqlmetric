//! PostgreSQL 17's calendar: the Julian day of a proleptic Gregorian date and back, as its `date2j` and `j2date` compute them, and a date's ISO text.

use crate::constants::FEBRUARY;

/// The Julian day of `year`-`month`-`day`, where year 0 is 1 BC, as PostgreSQL's `date2j` computes it.
pub(crate) fn date_to_julian(year: i64, month: i64, day: i64) -> i64 {
    let (month, year): (i64, i64) = match month > FEBRUARY {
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

/// `year`-`month`-`day` written as PostgreSQL's ISO DateStyle writes a date: the year with at least four digits, and ` BC` after a year before 1.
pub(crate) fn date_text(year: i64, month: i64, day: i64) -> String {
    match year > 0 {
        true => format!("{year:04}-{month:02}-{day:02}"),
        false => format!("{:04}-{month:02}-{day:02} BC", 1 - year),
    }
}
