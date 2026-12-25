//! `iso_week`: a date's ISO 8601 week and week-numbering year.

use crate::constants::{DAYS_PER_WEEK, LATE_ISO_WEEK};
use crate::values::_helpers::temporal::calendar::date_to_julian;

/// The ISO 8601 week of `year`-`month`-`day` and the year it belongs to (year 0 being 1 BC), as PostgreSQL's `date2isoweek` and `date2isoyear` compute them: a year's first week starts on the Monday on or before 4 January.
pub(crate) fn iso_week(year: i64, month: i64, day: i64) -> (i64, i64) {
    let julian: i64 = date_to_julian(year, month, day);
    let first_monday = |year: i64| {
        let fourth: i64 = date_to_julian(year, 1, 4);
        fourth - fourth.rem_euclid(i64::from(DAYS_PER_WEEK))
    };
    let (mut week_year, mut monday): (i64, i64) = (year, first_monday(year));
    if julian < monday {
        week_year = year - 1;
        monday = first_monday(week_year);
    }
    let mut week: i64 = (julian - monday) / i64::from(DAYS_PER_WEEK) + 1;
    if week >= LATE_ISO_WEEK {
        let next: i64 = first_monday(week_year + 1);
        if julian >= next {
            week = (julian - next) / i64::from(DAYS_PER_WEEK) + 1;
            week_year += 1;
        }
    }
    (week, week_year)
}
