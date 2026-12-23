//! `to_char(timestamp, text)` and `to_char(timestamp with time zone, text)`, as PostgreSQL 17's `parse_format` reads a pattern and `DCH_to_char` writes it, with the C locale's English names.

use crate::constants::{
    DAYS_PER_WEEK, HALF_DAY_HOURS, POSTGRES_EPOCH_JDATE, SECS_PER_HOUR, SECS_PER_MINUTE,
};
use crate::eval::_helpers::temporal::arithmetic::timestamp_infinity;
use crate::eval::_helpers::temporal::fields::fields;
use crate::values::main::date_days::date_days;
use crate::values::main::iso_week::iso_week;
use crate::values::main::template_nodes::template_nodes;
use crate::values::models::{Action, Case, Key, Node};

/// The digits of a second's fraction a timestamp holds.
const FRACTION_DIGITS: u32 = 6;

const MONTH_NAMES: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const DAY_NAMES: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// The months in Roman numerals, from December, as PostgreSQL's `rm_months_upper` lists them.
const ROMAN_MONTHS: [&str; 12] = [
    "XII", "XI", "X", "IX", "VIII", "VII", "VI", "V", "IV", "III", "II", "I",
];

/// The width a full name is padded to, and a Roman month.
const NAME_WIDTH: usize = 9;
const ROMAN_WIDTH: usize = 4;

/// The letters of a name's abbreviation.
const ABBREVIATION_LETTERS: usize = 3;

/// The weekday of 2000-01-01, a Saturday, counting Sunday as 0.
const EPOCH_WEEKDAY: i64 = 6;

/// The zone a `timestamp with time zone` is written in: its offset east of UTC in seconds and its abbreviation, none for a fixed offset.
pub(crate) struct WrittenZone {
    pub(crate) offset: i64,
    pub(crate) abbreviation: Option<String>,
}

/// `to_char` of the local time `micros` from 2000-01-01 with `pattern`; none, which is NULL, for an infinite time or an empty pattern. `zone` is the zone of a `timestamp with time zone`, none for a `timestamp`.
pub(crate) fn timestamp_text(
    micros: i64,
    pattern: &str,
    zone: Option<&WrittenZone>,
) -> Option<String> {
    if pattern.is_empty() || timestamp_infinity(micros).is_some() {
        return None;
    }
    let mut text: String = String::new();
    for node in template_nodes(pattern) {
        match node {
            Node::Literal(character, _) => text.push(character),
            Node::Action(action) => {
                let (written, number) = key_text(micros, action, zone);
                text.push_str(&written);
                if let (Some(case), true) = (action.ordinal, number) {
                    text.push_str(&ordinal_ending(&written, case));
                }
            }
        }
    }
    Some(text)
}

/// What `action`'s pattern writes for the local time `micros`, and whether `TH` may follow it.
fn key_text(micros: i64, action: Action, zone: Option<&WrittenZone>) -> (String, bool) {
    let Action {
        key,
        fill,
        translated,
        ..
    } = action;
    let at = fields(micros);
    let days: i64 = micros.div_euclid(crate::constants::USECS_PER_DAY);
    let weekday: i64 = (days + EPOCH_WEEKDAY).rem_euclid(i64::from(DAYS_PER_WEEK));
    let day_of_year: i64 = days - date_days(at.year, 1, 1) + 1;
    let (iso_week_number, iso_year) = iso_week(at.year, at.month, at.day);
    let iso_weekday: i64 = match weekday {
        0 => i64::from(DAYS_PER_WEEK),
        _ => weekday,
    };
    let year: i64 = written_year(at.year);
    let offset: i64 = zone.map_or(0, |zone| zone.offset);
    let number = |value: i64, width: usize| (padded(value, width, fill), true);
    let month: usize = usize::try_from(at.month - 1).unwrap_or_default();
    let weekday_index: usize = usize::try_from(weekday).unwrap_or_default();
    let unpadded: bool = fill || translated;
    match key {
        Key::Meridiem { periods, lower } => {
            let afternoon: bool = at.hour >= HALF_DAY_HOURS;
            let text: &str = match (afternoon, periods) {
                (true, true) => "P.M.",
                (true, false) => "PM",
                (false, true) => "A.M.",
                (false, false) => "AM",
            };
            (lowered(text, lower), false)
        }
        Key::Era { periods, lower } => {
            let text: &str = match (at.year <= 0, periods) {
                (true, true) => "B.C.",
                (true, false) => "BC",
                (false, true) => "A.D.",
                (false, false) => "AD",
            };
            (lowered(text, lower), false)
        }
        Key::Century => {
            let century: i64 = match at.year > 0 {
                true => (at.year - 1) / 100 + 1,
                false => at.year / 100 - 1,
            };
            let width: usize = match (century >= 0, (-99..=99).contains(&century)) {
                (_, false) => 0,
                (true, true) => 2,
                (false, true) => 3,
            };
            number(century, width)
        }
        Key::DayName(case) => (
            named(DAY_NAMES[weekday_index], case, NAME_WIDTH, unpadded),
            false,
        ),
        Key::DayAbbreviation(case) => (
            named(
                &DAY_NAMES[weekday_index][..ABBREVIATION_LETTERS],
                case,
                0,
                true,
            ),
            false,
        ),
        Key::DayOfYear => number(day_of_year, 3),
        Key::DayOfMonth => number(at.day, 2),
        Key::WeekDay => (format!("{}", weekday + 1), true),
        Key::Millisecond => fraction(at.micros, 3),
        Key::Microsecond => fraction(at.micros, 6),
        Key::Fraction(digits) => fraction(at.micros, digits),
        Key::Exact => (String::new(), false),
        Key::Hour24 => number(at.hour, 2),
        Key::Hour12 => number(
            match at.hour % HALF_DAY_HOURS {
                0 => HALF_DAY_HOURS,
                hour => hour,
            },
            2,
        ),
        Key::IsoDayOfYear => number(
            (iso_week_number - 1) * i64::from(DAYS_PER_WEEK) + iso_weekday,
            3,
        ),
        Key::IsoWeekDay => (format!("{iso_weekday}"), true),
        Key::IsoWeek => number(iso_week_number, 2),
        Key::IsoYear(digits) => year_digits(written_year(iso_year), digits, fill),
        Key::Julian => (format!("{}", days + POSTGRES_EPOCH_JDATE), true),
        Key::Minute => number(at.minute, 2),
        Key::Month => number(at.month, 2),
        Key::MonthName(case) => (named(MONTH_NAMES[month], case, NAME_WIDTH, unpadded), false),
        Key::MonthAbbreviation(case) => (
            named(&MONTH_NAMES[month][..ABBREVIATION_LETTERS], case, 0, true),
            false,
        ),
        Key::Offset => {
            let mut text: String = format!(
                "{}{}",
                sign(offset),
                padded(offset.abs() / SECS_PER_HOUR, 2, fill)
            );
            let minutes: i64 = offset.abs() % SECS_PER_HOUR / SECS_PER_MINUTE;
            if offset.abs() % SECS_PER_HOUR != 0 {
                text.push_str(&format!(":{minutes:02}"));
            }
            (text, false)
        }
        Key::Quarter => (format!("{}", (at.month - 1) / 3 + 1), true),
        Key::RomanMonth { lower } => {
            let roman: &str = ROMAN_MONTHS[ROMAN_MONTHS.len() - 1 - month];
            let roman: String = lowered(roman, lower);
            (
                match fill {
                    true => roman,
                    false => format!("{roman:<ROMAN_WIDTH$}"),
                },
                false,
            )
        }
        Key::SecondsOfDay => (
            format!(
                "{}",
                at.hour * SECS_PER_HOUR + at.minute * SECS_PER_MINUTE + at.second
            ),
            true,
        ),
        Key::Second => number(at.second, 2),
        Key::OffsetHours => (
            format!("{}{:02}", sign(offset), offset.abs() / SECS_PER_HOUR),
            false,
        ),
        Key::OffsetMinutes => (
            format!("{:02}", offset.abs() % SECS_PER_HOUR / SECS_PER_MINUTE),
            false,
        ),
        Key::ZoneName { lower } => (
            zone.and_then(|zone| zone.abbreviation.as_deref())
                .map(|name| match lower {
                    true => name.to_ascii_lowercase(),
                    false => name.to_owned(),
                })
                .unwrap_or_default(),
            false,
        ),
        Key::WeekOfYear => number((day_of_year - 1) / i64::from(DAYS_PER_WEEK) + 1, 2),
        Key::WeekOfMonth => (
            format!("{}", (at.day - 1) / i64::from(DAYS_PER_WEEK) + 1),
            true,
        ),
        Key::YearWithComma => (format!("{},{:03}", year / 1_000, year % 1_000), true),
        Key::Year(digits) => year_digits(year, digits, fill),
    }
}

/// The first `digits` digits of a second's `micros`, padded to `digits`; `FM` leaves them padded.
fn fraction(micros: i64, digits: u32) -> (String, bool) {
    let divisor: i64 = 10_i64.pow(FRACTION_DIGITS - digits);
    (
        padded(
            micros / divisor,
            usize::try_from(digits).unwrap_or_default(),
            false,
        ),
        true,
    )
}

/// A year as `to_char` writes it: a year before 1 AD (0 being 1 BC) counted back from 1 BC.
fn written_year(year: i64) -> i64 {
    match year <= 0 {
        true => 1 - year,
        false => year,
    }
}

/// `year`'s last `digits` digits, or all of them for four, padded to `digits` unless `fill`.
fn year_digits(year: i64, digits: u32, fill: bool) -> (String, bool) {
    let value: i64 = match digits {
        4 => year,
        _ => year % 10_i64.pow(digits),
    };
    let width: usize = match digits {
        1 => 1,
        _ => usize::try_from(digits).unwrap_or_default(),
    };
    (padded(value, width, fill && digits > 1), true)
}

/// `+` for an offset at or east of UTC, `-` west of it.
fn sign(offset: i64) -> char {
    match offset >= 0 {
        true => '+',
        false => '-',
    }
}

/// `value` padded with zeros to `width` characters, its sign counted, or unpadded when `fill`.
fn padded(value: i64, width: usize, fill: bool) -> String {
    match fill {
        true => value.to_string(),
        false => format!("{value:0width$}"),
    }
}

/// `name` in `case`, padded with spaces to `width` characters unless `unpadded`.
fn named(name: &str, case: Case, width: usize, unpadded: bool) -> String {
    let name: String = match case {
        Case::Upper => name.to_ascii_uppercase(),
        Case::Title => name.to_owned(),
        Case::Lower => name.to_ascii_lowercase(),
    };
    match unpadded {
        true => name,
        false => format!("{name:<width$}"),
    }
}

/// `text` in lower case when `lower`.
fn lowered(text: &str, lower: bool) -> String {
    match lower {
        true => text.to_ascii_lowercase(),
        false => text.to_owned(),
    }
}

/// The ordinal ending `get_th` gives the number `written` ends with, in `case`: `th` after a 1 before its last digit, else `st`, `nd` or `rd` after 1, 2 or 3.
fn ordinal_ending(written: &str, case: Case) -> String {
    let digits: Vec<char> = written.chars().collect();
    let last: Option<char> = digits.last().copied();
    let teen: bool = digits.len() > 1 && digits[digits.len() - 2] == '1';
    let ending: &str = match (teen, last) {
        (false, Some('1')) => "st",
        (false, Some('2')) => "nd",
        (false, Some('3')) => "rd",
        _ => "th",
    };
    match case {
        Case::Upper => ending.to_ascii_uppercase(),
        _ => ending.to_owned(),
    }
}
