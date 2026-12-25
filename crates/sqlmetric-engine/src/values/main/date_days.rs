//! `date_days`: a date's days from 2000-01-01, which is how `date`, `timestamp` and `timestamptz` count.

use crate::constants::POSTGRES_EPOCH_JDATE;
use crate::values::_helpers::temporal::calendar::date_to_julian;

/// The days from 2000-01-01 to `year`-`month`-`day`.
pub(crate) fn date_days(year: i64, month: i64, day: i64) -> i64 {
    date_to_julian(year, month, day) - POSTGRES_EPOCH_JDATE
}
