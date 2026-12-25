//! `time_zone_setting`: the zone a session's `TimeZone` setting names.

use crate::values::_helpers::temporal::zones::setting_zone;
use crate::values::models::Zone;

/// The zone `setting` names, as PostgreSQL 17 reads a `TimeZone` setting: an IANA zone in any case, or a POSIX zone without daylight time, such as `UTC+3`; none for another form.
pub fn time_zone_setting(setting: &str) -> Option<Zone> {
    setting_zone(setting)
}
