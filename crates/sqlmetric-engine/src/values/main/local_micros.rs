//! `local_micros`: a UTC instant as the local time a zone gives it.

use crate::constants::USECS_PER_SEC;
use crate::values::_helpers::temporal::zones::utc_offset;
use crate::values::models::Zone;

/// The local time, in microseconds from 2000-01-01, of the UTC instant `micros` in `zone`.
pub(crate) fn local_micros(micros: i64, zone: Zone) -> i64 {
    micros + utc_offset(zone, micros) * USECS_PER_SEC
}
