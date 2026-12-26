//! `zone_written`: how a zone is written at an instant, by its offset and abbreviation.

use crate::values::_helpers::temporal::zones::{utc_offset, zone_abbreviation};
use crate::values::models::Zone;

/// The offset, in seconds east of UTC, `zone` gives the UTC instant `micros` from 2000-01-01, and its abbreviation there, none for a fixed offset.
pub(crate) fn zone_written(zone: Zone, micros: i64) -> (i64, Option<String>) {
    (utc_offset(zone, micros), zone_abbreviation(zone, micros))
}
