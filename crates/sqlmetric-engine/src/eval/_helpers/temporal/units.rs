//! The unit a `date_trunc`, `date_part` or `extract` names, read as PostgreSQL 17's `DecodeUnits` and `DecodeSpecial` read it, and its refusals.

use crate::constants::{
    FEATURE_NOT_SUPPORTED, INVALID_PARAMETER_VALUE, UNIT_NAME_BYTES, UNIT_TOKEN_BYTES,
};
use crate::errors::EngineError;

/// A date or time unit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Microsecond,
    Millisecond,
    Second,
    Minute,
    Hour,
    Day,
    Week,
    Month,
    Quarter,
    Year,
    Decade,
    Century,
    Millennium,
    TimeZone,
    TimeZoneHour,
    TimeZoneMinute,
    DayOfWeek,
    IsoDayOfWeek,
    DayOfYear,
    IsoYear,
    Julian,
    Epoch,
    /// A reserved word other than `epoch`, such as `now` or `infinity`.
    OtherReserved,
}

/// PostgreSQL's `deltatktbl`: the unit names `DecodeUnits` reads. Its `@` and `ago` are not units, so they are left out.
const INTERVAL_UNITS: [(&str, Unit); 59] = [
    ("c", Unit::Century),
    ("cent", Unit::Century),
    ("centuries", Unit::Century),
    ("century", Unit::Century),
    ("d", Unit::Day),
    ("day", Unit::Day),
    ("days", Unit::Day),
    ("dec", Unit::Decade),
    ("decade", Unit::Decade),
    ("decades", Unit::Decade),
    ("decs", Unit::Decade),
    ("h", Unit::Hour),
    ("hour", Unit::Hour),
    ("hours", Unit::Hour),
    ("hr", Unit::Hour),
    ("hrs", Unit::Hour),
    ("m", Unit::Minute),
    ("microsecon", Unit::Microsecond),
    ("mil", Unit::Millennium),
    ("millennia", Unit::Millennium),
    ("millennium", Unit::Millennium),
    ("millisecon", Unit::Millisecond),
    ("mils", Unit::Millennium),
    ("min", Unit::Minute),
    ("mins", Unit::Minute),
    ("minute", Unit::Minute),
    ("minutes", Unit::Minute),
    ("mon", Unit::Month),
    ("mons", Unit::Month),
    ("month", Unit::Month),
    ("months", Unit::Month),
    ("ms", Unit::Millisecond),
    ("msec", Unit::Millisecond),
    ("msecond", Unit::Millisecond),
    ("mseconds", Unit::Millisecond),
    ("msecs", Unit::Millisecond),
    ("qtr", Unit::Quarter),
    ("quarter", Unit::Quarter),
    ("s", Unit::Second),
    ("sec", Unit::Second),
    ("second", Unit::Second),
    ("seconds", Unit::Second),
    ("secs", Unit::Second),
    ("timezone", Unit::TimeZone),
    ("timezone_h", Unit::TimeZoneHour),
    ("timezone_m", Unit::TimeZoneMinute),
    ("us", Unit::Microsecond),
    ("usec", Unit::Microsecond),
    ("usecond", Unit::Microsecond),
    ("useconds", Unit::Microsecond),
    ("usecs", Unit::Microsecond),
    ("w", Unit::Week),
    ("week", Unit::Week),
    ("weeks", Unit::Week),
    ("y", Unit::Year),
    ("year", Unit::Year),
    ("years", Unit::Year),
    ("yr", Unit::Year),
    ("yrs", Unit::Year),
];

/// The units and reserved words of PostgreSQL's `datetktbl`, which `DecodeSpecial` reads when `DecodeUnits` knows a name not.
const DATE_TOKENS: [(&str, Unit); 22] = [
    ("+infinity", Unit::OtherReserved),
    ("-infinity", Unit::OtherReserved),
    ("allballs", Unit::OtherReserved),
    ("d", Unit::Day),
    ("dow", Unit::DayOfWeek),
    ("doy", Unit::DayOfYear),
    ("epoch", Unit::Epoch),
    ("h", Unit::Hour),
    ("infinity", Unit::OtherReserved),
    ("isodow", Unit::IsoDayOfWeek),
    ("isoyear", Unit::IsoYear),
    ("j", Unit::Julian),
    ("jd", Unit::Julian),
    ("julian", Unit::Julian),
    ("m", Unit::Month),
    ("mm", Unit::Minute),
    ("now", Unit::OtherReserved),
    ("s", Unit::Second),
    ("today", Unit::OtherReserved),
    ("tomorrow", Unit::OtherReserved),
    ("y", Unit::Year),
    ("yesterday", Unit::OtherReserved),
];

/// `units` as PostgreSQL's `downcase_truncate_identifier` leaves it: ASCII letters in lower case, cut to the bytes of a name.
pub(crate) fn lower_units(units: &str) -> String {
    let lower: String = units.to_ascii_lowercase();
    let mut end: usize = lower.len().min(UNIT_NAME_BYTES);
    while !lower.is_char_boundary(end) {
        end -= 1;
    }
    lower[..end].to_owned()
}

/// The entry of `table` that `lowunits` names, compared on the bytes of a token as `strncmp` compares them.
fn looked_up(table: &[(&str, Unit)], lowunits: &str) -> Option<Unit> {
    let key: &[u8] = &lowunits.as_bytes()[..lowunits.len().min(UNIT_TOKEN_BYTES)];
    table
        .iter()
        .find(|(token, _)| token.as_bytes() == key)
        .map(|(_, unit)| *unit)
}

/// The unit `lowunits` names to `date_trunc`, which reads only `DecodeUnits`' names.
pub(crate) fn truncation_unit(lowunits: &str) -> Option<Unit> {
    looked_up(&INTERVAL_UNITS, lowunits)
}

/// The unit `lowunits` names to `date_part` and `extract`: `DecodeUnits`' name, else `DecodeSpecial`'s unit or reserved word.
pub(crate) fn field_unit(lowunits: &str) -> Option<Unit> {
    truncation_unit(lowunits).or_else(|| looked_up(&DATE_TOKENS, lowunits))
}

/// PostgreSQL's refusal of a unit it does not know for `type_name`.
pub(crate) fn unit_not_recognized(lowunits: &str, type_name: &str) -> EngineError {
    EngineError::new(
        INVALID_PARAMETER_VALUE,
        format!("unit \"{lowunits}\" not recognized for type {type_name}"),
    )
}

/// PostgreSQL's refusal of a unit it knows but does not compute for `type_name`.
pub(crate) fn unit_not_supported(lowunits: &str, type_name: &str) -> EngineError {
    EngineError::new(
        FEATURE_NOT_SUPPORTED,
        format!("unit \"{lowunits}\" not supported for type {type_name}"),
    )
}
