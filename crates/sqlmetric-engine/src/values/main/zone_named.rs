//! `zone_named`: the zone `AT TIME ZONE` names.

use crate::constants::ZONE_ABBREVIATIONS;
use crate::values::_helpers::temporal::zones::setting_zone;
use crate::values::models::Zone;

/// The zone `AT TIME ZONE` reads `name` as, as PostgreSQL's `DecodeTimezoneName` reads it: a fixed abbreviation of the `Default` set in any case first, then an IANA zone or a POSIX zone without daylight time; none for others, including the set's abbreviations that name a zone.
pub(crate) fn zone_named(name: &str) -> Option<Zone> {
    let lower: String = name.to_ascii_lowercase();
    match ZONE_ABBREVIATIONS
        .iter()
        .find(|(abbreviation, _)| *abbreviation == lower)
    {
        Some((_, offset)) => Some(Zone::Fixed(*offset)),
        None => setting_zone(name),
    }
}
