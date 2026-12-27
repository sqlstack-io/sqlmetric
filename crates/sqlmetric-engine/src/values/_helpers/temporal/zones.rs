//! A session's time zone and the offsets it gives, as PostgreSQL 17 reads them from the IANA database: by its name in any case, or a fixed offset written in POSIX's form.

use chrono::{DateTime, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeZone};
use chrono_tz::{OffsetName, TZ_VARIANTS, Tz};

use crate::constants::{
    MIN_ZONE_NAME_LETTERS, REDEFINED_ZONES, RULE_YEARS, SECS_PER_HOUR, SECS_PER_MINUTE,
    USECS_PER_DAY, USECS_PER_SEC,
};
use crate::values::main::date_days::date_days;
use crate::values::main::days_date::days_date;
use crate::values::main::month_days::month_days;
use crate::values::models::Zone;

/// The IANA zone named `name`, in any case; none for the names tzdata 2024b redefined, whose history before 1900 PostgreSQL 17's data gives otherwise.
pub(crate) fn named_zone(name: &str) -> Option<Tz> {
    if REDEFINED_ZONES
        .iter()
        .any(|redefined| redefined.eq_ignore_ascii_case(name))
    {
        return None;
    }
    TZ_VARIANTS
        .iter()
        .find(|zone| zone.name().eq_ignore_ascii_case(name))
        .copied()
}

/// Whether `name`, in any case, names an IANA zone, the ones tzdata 2024b redefined included.
pub(crate) fn zone_name_known(name: &str) -> bool {
    TZ_VARIANTS
        .iter()
        .any(|zone| zone.name().eq_ignore_ascii_case(name))
}

/// The zone a `TimeZone` setting names: an IANA zone in any case, or a POSIX zone without daylight time, such as `UTC+3` or `<+02>-02`, whose offset counts hours west of UTC.
pub(crate) fn setting_zone(setting: &str) -> Option<Zone> {
    if let Some(zone) = named_zone(setting) {
        return Some(Zone::Named(zone));
    }
    let rest: &str = match setting.strip_prefix('<') {
        Some(quoted) => &quoted[quoted.find('>')? + 1..],
        None => setting.trim_start_matches(|c: char| c.is_ascii_alphabetic()),
    };
    let named: usize = setting.len() - rest.len();
    if named < MIN_ZONE_NAME_LETTERS && !setting.starts_with('<') {
        return None;
    }
    let (sign, digits): (i64, &str) = match rest.as_bytes().first() {
        Some(b'+') => (1, &rest[1..]),
        Some(b'-') => (-1, &rest[1..]),
        _ => (1, rest),
    };
    let mut seconds: i64 = 0;
    let mut parts = digits.split(':');
    for scale in [SECS_PER_HOUR, SECS_PER_MINUTE, 1] {
        match parts.next() {
            Some(part) if !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()) => {
                seconds += match part.parse::<i64>() {
                    Ok(value) => value * scale,
                    Err(_) => return None,
                };
            }
            Some(_) => return None,
            None => break,
        }
    }
    if parts.next().is_some() || digits.is_empty() {
        return None;
    }
    match i32::try_from(-sign * seconds) {
        Ok(offset) => Some(Zone::Fixed(offset)),
        Err(_) => None,
    }
}

/// The UTC instant `micros` from 2000-01-01 as chrono's, clamped to chrono's years.
fn naive(micros: i64) -> NaiveDateTime {
    let epoch: NaiveDateTime = NaiveDate::from_ymd_opt(2000, 1, 1)
        .unwrap_or_default()
        .and_hms_opt(0, 0, 0)
        .unwrap_or_default();
    let seconds: i64 = micros.div_euclid(USECS_PER_SEC);
    epoch
        .checked_add_signed(chrono::TimeDelta::seconds(seconds))
        .unwrap_or(match micros < 0 {
            true => NaiveDateTime::MIN,
            false => NaiveDateTime::MAX,
        })
}

/// `micros` moved, by whole days, from a year after `RULE_YEARS` into the year of `RULE_YEARS` with the same leap day and first weekday.
fn in_rule_years(micros: i64) -> i64 {
    let days: i64 = micros.div_euclid(USECS_PER_DAY);
    let (year, _, _) = days_date(days);
    if year <= *RULE_YEARS.end() {
        return micros;
    }
    let calendar = |year: i64| (month_days(year, 2), date_days(year, 1, 1).rem_euclid(7));
    let same: Option<i64> = RULE_YEARS
        .clone()
        .find(|each| calendar(*each) == calendar(year));
    match same {
        Some(same) => micros + (date_days(same, 1, 1) - date_days(year, 1, 1)) * USECS_PER_DAY,
        None => micros,
    }
}

/// The offset, in seconds east of UTC, `zone` gives the UTC instant `micros` from 2000-01-01.
pub(crate) fn utc_offset(zone: Zone, micros: i64) -> i64 {
    match zone {
        Zone::Fixed(seconds) => i64::from(seconds),
        Zone::Named(zone) => i64::from(
            zone.offset_from_utc_datetime(&naive(in_rule_years(micros)))
                .fix()
                .local_minus_utc(),
        ),
    }
}

/// The abbreviation `zone` gives the UTC instant `micros` from 2000-01-01, such as `EST`, or its offset as tzdata's `%z` writes one, such as `+1030`; none for a fixed offset.
pub(crate) fn zone_abbreviation(zone: Zone, micros: i64) -> Option<String> {
    let Zone::Named(named) = zone else {
        return None;
    };
    let offset = named.offset_from_utc_datetime(&naive(in_rule_years(micros)));
    if let Some(abbreviation) = offset.abbreviation() {
        return Some(abbreviation.to_owned());
    }
    let seconds: i64 = i64::from(offset.fix().local_minus_utc());
    let sign: char = match seconds < 0 {
        true => '-',
        false => '+',
    };
    let seconds: i64 = seconds.abs();
    let (hours, minutes, rest) = (
        seconds / SECS_PER_HOUR,
        seconds % SECS_PER_HOUR / SECS_PER_MINUTE,
        seconds % SECS_PER_MINUTE,
    );
    Some(match (minutes, rest) {
        (0, 0) => format!("{sign}{hours:02}"),
        (_, 0) => format!("{sign}{hours:02}{minutes:02}"),
        _ => format!("{sign}{hours:02}{minutes:02}{rest:02}"),
    })
}

/// The offset, in seconds east of UTC, `zone` gives the local time `micros` from 2000-01-01, as PostgreSQL's `DetermineTimeZoneOffset` settles it: a time a spring-forward transition skips takes the offset before it, and a time a fall-back transition repeats takes the offset after it.
pub(crate) fn local_offset(zone: Zone, micros: i64) -> i64 {
    let Zone::Named(named) = zone else {
        return utc_offset(zone, micros);
    };
    let offset = |time: DateTime<Tz>| i64::from(time.offset().fix().local_minus_utc());
    let micros: i64 = in_rule_years(micros);
    match named.from_local_datetime(&naive(micros)) {
        LocalResult::Single(time) => offset(time),
        LocalResult::Ambiguous(_, later) => offset(later),
        LocalResult::None => utc_offset(zone, micros - USECS_PER_DAY),
    }
}
