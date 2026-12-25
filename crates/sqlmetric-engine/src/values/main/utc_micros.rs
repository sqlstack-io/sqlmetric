//! `utc_micros`: a local time as the UTC instant it is in a zone.

use crate::constants::USECS_PER_SEC;
use crate::values::_helpers::temporal::zones::local_offset;
use crate::values::models::Zone;

/// The UTC instant of the local time `micros` in `zone`.
pub(crate) fn utc_micros(micros: i64, zone: Zone) -> i64 {
    micros - local_offset(zone, micros) * USECS_PER_SEC
}
