//! `month_days`: the days in a month of PostgreSQL's proleptic Gregorian calendar.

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
