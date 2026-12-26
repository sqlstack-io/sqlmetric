//! `days_date`: the date some days from 2000-01-01.

use crate::constants::POSTGRES_EPOCH_JDATE;
use crate::values::_helpers::temporal::calendar::julian_to_date;

/// The year, month and day `days` after 2000-01-01.
pub(crate) fn days_date(days: i64) -> (i64, i64, i64) {
    julian_to_date(days + POSTGRES_EPOCH_JDATE)
}
