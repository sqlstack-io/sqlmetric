//! Text read with a date and time template, as PostgreSQL 17's `DCH_from_char` reads it and `do_to_timestamp` turns what it read into a date and time, for `to_date` and `to_timestamp`. Templates with a zone, an ISO week date, a Julian day or `Y,YYY` are left to the fallback.

use crate::constants::{
    DATETIME_FIELD_OVERFLOW, DAYS_PER_WEEK, FEATURE_NOT_SUPPORTED, HALF_DAY_HOURS, HOURS_PER_DAY,
    INVALID_DATETIME_FORMAT, MINUTES_PER_HOUR, MONTHS_PER_YEAR, SECS_PER_HOUR, SECS_PER_MINUTE,
    USECS_PER_SEC,
};
use crate::errors::EngineError;
use crate::values::_helpers::temporal::template_input::{
    c_space, key_reads_digits, template_input,
};
use crate::values::models::{Action, Key, LiteralKind, Node, ReadFields};

/// The names `to_date` reads, in the order PostgreSQL searches them.
const MONTHS_FULL: [&str; 12] = [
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
const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS_FULL: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];
const DAYS_SHORT: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MERIDIEMS: [&str; 4] = ["am", "pm", "AM", "PM"];
const MERIDIEMS_LONG: [&str; 4] = ["a.m.", "p.m.", "A.M.", "P.M."];
const ERAS: [&str; 4] = ["ad", "bc", "AD", "BC"];
const ERAS_LONG: [&str; 4] = ["a.d.", "b.c.", "A.D.", "B.C."];
const ROMAN_MONTHS: [&str; 12] = [
    "xii", "xi", "x", "ix", "viii", "vii", "vi", "v", "iv", "iii", "ii", "i",
];

/// The days before each month's first, in a common year and a leap year, as `do_to_timestamp`'s `ysum` lists them.
const YEAR_SUMS: [[i32; 13]; 2] = [
    [0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334, 365],
    [0, 31, 60, 91, 121, 152, 182, 213, 244, 274, 305, 335, 366],
];

/// The days of each month, in a common year and a leap year, as `day_tab` lists them.
const MONTH_DAYS: [[i32; 12]; 2] = [
    [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31],
    [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31],
];

/// The digits of a full year's pattern, `YYYY`, which reads its year as written.
const FULL_YEAR_DIGITS: u32 = 4;

/// The most digits of a year a century, `CC`, completes.
const CENTURY_YEAR_DIGITS: i32 = 2;

/// The width of a field that reads a year's last digits up to which `adjust_partial_year_to_2020` reads them as a year near 2020.
const FULL_YEAR_WIDTH: usize = 4;

/// The years `adjust_partial_year_to_2020` moves into a century: below 70 into the 2000s, below 100 into the 1900s, below 520 into the 2000s, below 1000 into the 1000s.
const PARTIAL_YEARS: [(i32, i32); 4] = [(70, 2000), (100, 1900), (520, 2000), (1000, 1000)];

/// Years in a century.
const CENTURY_YEARS: i32 = 100;

/// The characters a `TH` suffix covers in the text.
const ORDINAL_LETTERS: usize = 2;

/// What `DCH_from_char` read: PostgreSQL's `TmFromChar`, each field 0 until read.
#[derive(Clone, Copy, Debug, Default)]
struct FromChar {
    hh: i32,
    pm: i32,
    mi: i32,
    ss: i32,
    ssss: i32,
    d: i32,
    dd: i32,
    ddd: i32,
    mm: i32,
    ms: i32,
    year: i32,
    bc: i32,
    ww: i32,
    w: i32,
    cc: i32,
    us: i32,
    ff: i32,
    yysz: i32,
    clock_12: bool,
}

/// A field of `FromChar` that `from_char_set_int` sets.
#[derive(Clone, Copy, Debug)]
enum Slot {
    Hour,
    Pm,
    Minute,
    Second,
    SecondsOfDay,
    WeekDay,
    DayOfMonth,
    DayOfYear,
    Month,
    Millisecond,
    Year,
    Bc,
    WeekOfYear,
    WeekOfMonth,
    Century,
    Microsecond,
}

/// Whether the engine reads text with `template`: every pattern but the zones, the ISO week date's, `J` and `Y,YYY`.
pub(crate) fn template_read(template: &str) -> bool {
    template_input(template).iter().all(|node| match node {
        Node::Action(action) => !unread(action.key),
        Node::Literal(..) => true,
    })
}

/// Whether the engine leaves the pattern `key` to the fallback.
fn unread(key: Key) -> bool {
    matches!(
        key,
        Key::ZoneName { .. }
            | Key::Offset
            | Key::OffsetHours
            | Key::OffsetMinutes
            | Key::IsoDayOfYear
            | Key::IsoWeekDay
            | Key::IsoWeek
            | Key::IsoYear(_)
            | Key::Julian
            | Key::YearWithComma
    )
}

/// `text` read with `template`, as `do_to_timestamp` reads it outside standard mode.
pub(crate) fn formatted_input(text: &str, template: &str) -> Result<ReadFields, EngineError> {
    let mut reader: Reader = Reader {
        text,
        at: 0,
        exact: false,
        extra_skip: 0,
        read: FromChar::default(),
        nodes: template_input(template),
    };
    reader.read_all()?;
    fields(reader.read, text)
}

/// `DCH_from_char`'s state: the text and where it reads, whether `FX` asks for exact matching, the spaces it skipped that a literal may stand for, what it read, and the template's nodes.
struct Reader<'a> {
    text: &'a str,
    at: usize,
    exact: bool,
    extra_skip: i32,
    read: FromChar,
    nodes: Vec<Node>,
}

/// An invalid datetime format refusal with `message`.
fn format_error(message: String) -> EngineError {
    EngineError::new(INVALID_DATETIME_FORMAT, message)
}

/// The field overflow refusal of `text` read as a timestamp.
fn field_overflow(text: &str) -> EngineError {
    EngineError::new(
        DATETIME_FIELD_OVERFLOW,
        format!("date/time field value out of range: \"{text}\""),
    )
}

/// C's `strtol` over `bytes`: leading spaces, a sign and decimal digits, giving the value, none when it overflows a `long`, and the bytes it read, 0 when it read no digits.
fn strtol(bytes: &[u8]) -> (Option<i64>, usize) {
    let mut at: usize = 0;
    while at < bytes.len() && c_space(char::from(bytes[at])) {
        at += 1;
    }
    let negative: bool = bytes.get(at) == Some(&b'-');
    if matches!(bytes.get(at), Some(b'-' | b'+')) {
        at += 1;
    }
    let start: usize = at;
    let mut value: Option<i64> = Some(0);
    while at < bytes.len() && bytes[at].is_ascii_digit() {
        let digit: i64 = i64::from(bytes[at] - b'0');
        value = value
            .and_then(|value| value.checked_mul(10))
            .and_then(|value| match negative {
                true => value.checked_sub(digit),
                false => value.checked_add(digit),
            });
        at += 1;
    }
    match at == start {
        true => (Some(0), 0),
        false => (value, at),
    }
}

/// Whether the byte `byte` is a separator: printable ASCII other than a letter or digit.
fn separator(byte: u8) -> bool {
    byte.is_ascii_graphic() && !byte.is_ascii_alphanumeric()
}

/// `year` read from fewer than four digits moved near 2020, as `adjust_partial_year_to_2020` moves it.
fn near_2020(year: i32) -> i32 {
    PARTIAL_YEARS
        .iter()
        .find(|(below, _)| year < *below)
        .map_or(year, |(_, added)| year.wrapping_add(*added))
}

/// The factor that scales a fraction read from `width` characters to `digits` digits.
fn fraction_scale(width: usize, digits: u32) -> i32 {
    match u32::try_from(width) {
        Ok(width) if (1..digits).contains(&width) => 10_i32.pow(digits - width),
        _ => 1,
    }
}

/// Whether `year` is a leap year, as `isleap` reads it.
fn leap(year: i32) -> usize {
    usize::from(year % 4 == 0 && (year % CENTURY_YEARS != 0 || year % 400 == 0))
}

impl Reader<'_> {
    /// The byte the reader is at, none at the end of the text.
    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// The reader moved past one character.
    fn step(&mut self) {
        self.at += self.text[self.at..]
            .chars()
            .next()
            .map_or(0, char::len_utf8);
    }

    /// The reader moved past spaces, counting them in `extra_skip`.
    fn skip_spaces(&mut self) {
        while self.byte().is_some_and(|byte| c_space(char::from(byte))) {
            self.at += 1;
            self.extra_skip += 1;
        }
    }

    /// Every node read, as `DCH_from_char`'s loop reads them until the template or the text ends.
    fn read_all(&mut self) -> Result<(), EngineError> {
        for index in 0..self.nodes.len() {
            if self.byte().is_none() {
                break;
            }
            let node: Node = self.nodes[index];
            let exact_key: bool = matches!(node, Node::Action(action) if action.key == Key::Exact);
            if !self.exact && !exact_key && (matches!(node, Node::Action(_)) || index == 0) {
                self.skip_spaces();
            }
            match node {
                Node::Literal(_, LiteralKind::Space | LiteralKind::Separator) => {
                    if self.exact {
                        self.step();
                        continue;
                    }
                    self.extra_skip -= 1;
                    if self
                        .byte()
                        .is_some_and(|byte| c_space(char::from(byte)) || separator(byte))
                    {
                        self.at += 1;
                        self.extra_skip += 1;
                    }
                    continue;
                }
                Node::Literal(_, LiteralKind::Character) => {
                    match !self.exact && self.extra_skip > 0 {
                        true => self.extra_skip -= 1,
                        false => self.step(),
                    }
                    continue;
                }
                Node::Action(action) => self.action(&action, index)?,
            }
            if !self.exact {
                self.extra_skip = 0;
                self.skip_spaces();
            }
        }
        Ok(())
    }

    /// The field `slot` of what was read.
    fn slot(&mut self, slot: Slot) -> &mut i32 {
        let read: &mut FromChar = &mut self.read;
        match slot {
            Slot::Hour => &mut read.hh,
            Slot::Pm => &mut read.pm,
            Slot::Minute => &mut read.mi,
            Slot::Second => &mut read.ss,
            Slot::SecondsOfDay => &mut read.ssss,
            Slot::WeekDay => &mut read.d,
            Slot::DayOfMonth => &mut read.dd,
            Slot::DayOfYear => &mut read.ddd,
            Slot::Month => &mut read.mm,
            Slot::Millisecond => &mut read.ms,
            Slot::Year => &mut read.year,
            Slot::Bc => &mut read.bc,
            Slot::WeekOfYear => &mut read.ww,
            Slot::WeekOfMonth => &mut read.w,
            Slot::Century => &mut read.cc,
            Slot::Microsecond => &mut read.us,
        }
    }

    /// `value` set in `slot`, as `from_char_set_int` sets it: refused when the slot already holds another value.
    fn set(&mut self, slot: Slot, value: i32, action: &Action) -> Result<(), EngineError> {
        let held: &mut i32 = self.slot(slot);
        if *held != 0 && *held != value {
            return Err(format_error(format!(
                "conflicting values for \"{}\" field in formatting string",
                action.name
            )));
        }
        *held = value;
        Ok(())
    }

    /// Whether the text after the node at `index` is known not to hold digits, as `is_next_separator` decides: after a `TH` suffix, at the template's end, before a pattern that reads no digits, or before a literal that is not a digit.
    fn next_separator(&self, index: usize) -> bool {
        if let Node::Action(action) = self.nodes[index]
            && action.ordinal.is_some()
        {
            return true;
        }
        match self.nodes.get(index + 1) {
            None => true,
            Some(Node::Action(next)) => !key_reads_digits(next.key),
            Some(Node::Literal(character, _)) => !character.is_ascii_digit(),
        }
    }

    /// An integer read for the pattern at `index`, as `from_char_parse_int_len` reads it: as many characters as it can in fill mode or before a separator, else exactly `width`; and the characters it read, the spaces before it counted.
    fn integer(&mut self, width: usize, index: usize) -> Result<(i32, usize), EngineError> {
        let Node::Action(action) = self.nodes[index] else {
            return Err(format_error("expected a pattern".to_owned()));
        };
        let start: usize = self.at;
        while self.byte().is_some_and(|byte| c_space(char::from(byte))) {
            self.at += 1;
        }
        let rest: &[u8] = &self.text.as_bytes()[self.at..];
        let copied: String = String::from_utf8_lossy(&rest[..width.min(rest.len())]).into_owned();
        let value: Option<i64> = match action.fill || self.next_separator(index) {
            true => {
                let (value, used) = strtol(&self.text.as_bytes()[start..]);
                self.at = start + used;
                value
            }
            false => {
                if rest.len() < width {
                    return Err(format_error(format!(
                        "source string too short for \"{}\" formatting field",
                        action.name
                    )));
                }
                let (value, used) = strtol(&rest[..width]);
                if used > 0 && used < width {
                    return Err(format_error(format!(
                        "invalid value \"{copied}\" for \"{}\"",
                        action.name
                    )));
                }
                self.at += used;
                value
            }
        };
        if self.at == start {
            return Err(format_error(format!(
                "invalid value \"{copied}\" for \"{}\"",
                action.name
            )));
        }
        match value.map(i32::try_from) {
            Some(Ok(value)) => Ok((value, self.at - start)),
            _ => Err(EngineError::new(
                DATETIME_FIELD_OVERFLOW,
                format!(
                    "value for \"{}\" in source string is out of range",
                    action.name
                ),
            )),
        }
    }

    /// An integer read for `action` at `index` from `width` characters and set in `slot`, answering the characters read.
    fn integer_in(&mut self, slot: Slot, width: usize, index: usize) -> Result<usize, EngineError> {
        let Node::Action(action) = self.nodes[index] else {
            return Err(format_error("expected a pattern".to_owned()));
        };
        let (value, used) = self.integer(width, index)?;
        self.set(slot, value, &action)?;
        if action.ordinal.is_some() {
            for _ in 0..ORDINAL_LETTERS {
                self.step();
            }
        }
        Ok(used)
    }

    /// Which of `names` the text starts with, in any case, the first in order, as `from_char_seq_search` finds it; the reader moves past it.
    fn name(&mut self, names: &[&str], action: &Action) -> Result<i32, EngineError> {
        let rest: &[u8] = &self.text.as_bytes()[self.at..];
        let found: Option<usize> = names.iter().position(|name| {
            rest.len() >= name.len() && rest[..name.len()].eq_ignore_ascii_case(name.as_bytes())
        });
        let Some(found) = found else {
            let word: &str = self.text[self.at..]
                .split(c_space)
                .next()
                .unwrap_or_default();
            return Err(format_error(format!(
                "invalid value \"{word}\" for \"{}\"",
                action.name
            )));
        };
        self.at += names[found].len();
        i32::try_from(found).map_err(|_| format_error("name index".to_owned()))
    }

    /// The pattern `action`, at `index`, read.
    fn action(&mut self, action: &Action, index: usize) -> Result<(), EngineError> {
        let width: usize = action.name.len();
        match action.key {
            Key::Exact => self.exact = true,
            Key::Meridiem { periods, .. } => {
                let names: &[&str] = match periods {
                    true => &MERIDIEMS_LONG,
                    false => &MERIDIEMS,
                };
                let found: i32 = self.name(names, action)?;
                self.set(Slot::Pm, found % 2, action)?;
                self.read.clock_12 = true;
            }
            Key::Era { periods, .. } => {
                let names: &[&str] = match periods {
                    true => &ERAS_LONG,
                    false => &ERAS,
                };
                let found: i32 = self.name(names, action)?;
                self.set(Slot::Bc, found % 2, action)?;
            }
            Key::Hour12 => {
                self.integer_in(Slot::Hour, 2, index)?;
                self.read.clock_12 = true;
            }
            Key::Hour24 => {
                self.integer_in(Slot::Hour, 2, index)?;
            }
            Key::Minute => {
                self.integer_in(Slot::Minute, width, index)?;
            }
            Key::Second => {
                self.integer_in(Slot::Second, width, index)?;
            }
            Key::SecondsOfDay => {
                self.integer_in(Slot::SecondsOfDay, width, index)?;
            }
            Key::Millisecond => {
                let used: usize = self.integer_in(Slot::Millisecond, 3, index)?;
                self.read.ms = self.read.ms.wrapping_mul(fraction_scale(used, 3));
            }
            Key::Fraction(digits) => {
                self.read.ff = i32::try_from(digits).unwrap_or_default();
                let used: usize = self.integer_in(
                    Slot::Microsecond,
                    usize::try_from(digits).unwrap_or_default(),
                    index,
                )?;
                self.read.us = self.read.us.wrapping_mul(fraction_scale(used, 6));
            }
            Key::Microsecond => {
                let used: usize = self.integer_in(Slot::Microsecond, 6, index)?;
                self.read.us = self.read.us.wrapping_mul(fraction_scale(used, 6));
            }
            Key::MonthName(_) | Key::MonthAbbreviation(_) => {
                let names: &[&str] = match action.key {
                    Key::MonthName(_) => &MONTHS_FULL,
                    _ => &MONTHS_SHORT,
                };
                let found: i32 = self.name(names, action)?;
                self.set(Slot::Month, found + 1, action)?;
            }
            Key::DayName(_) | Key::DayAbbreviation(_) => {
                let names: &[&str] = match action.key {
                    Key::DayName(_) => &DAYS_FULL,
                    _ => &DAYS_SHORT,
                };
                let found: i32 = self.name(names, action)?;
                self.set(Slot::WeekDay, found, action)?;
                self.read.d += 1;
            }
            Key::Month => {
                self.integer_in(Slot::Month, width, index)?;
            }
            Key::DayOfYear => {
                self.integer_in(Slot::DayOfYear, width, index)?;
            }
            Key::DayOfMonth => {
                self.integer_in(Slot::DayOfMonth, width, index)?;
            }
            Key::WeekDay => {
                self.integer_in(Slot::WeekDay, width, index)?;
            }
            Key::WeekOfYear => {
                self.integer_in(Slot::WeekOfYear, width, index)?;
            }
            Key::WeekOfMonth => {
                self.integer_in(Slot::WeekOfMonth, width, index)?;
            }
            Key::Century => {
                self.integer_in(Slot::Century, width, index)?;
            }
            Key::Quarter => {
                self.integer(width, index)?;
                if action.ordinal.is_some() {
                    for _ in 0..ORDINAL_LETTERS {
                        self.step();
                    }
                }
            }
            Key::Year(digits) => {
                let used: usize = self.integer_in(Slot::Year, width, index)?;
                if digits != FULL_YEAR_DIGITS && used < FULL_YEAR_WIDTH {
                    self.read.year = near_2020(self.read.year);
                }
                self.read.yysz = i32::try_from(digits).unwrap_or_default();
            }
            Key::RomanMonth { .. } => {
                let found: i32 = self.name(&ROMAN_MONTHS, action)?;
                self.set(Slot::Month, MONTHS_PER_YEAR as i32 - found, action)?;
            }
            _ => {
                return Err(EngineError::new(
                    FEATURE_NOT_SUPPORTED,
                    format!("\"{}\" is not read", action.name),
                ));
            }
        }
        Ok(())
    }
}

/// What `read` gives, as `do_to_timestamp` settles it, with its refusals; `text` names the input in them.
fn fields(read: FromChar, text: &str) -> Result<ReadFields, EngineError> {
    let mut read: FromChar = read;
    let (mut year, mut month, mut day) = (0_i32, 1_i32, 1_i32);
    let (mut hour, mut minute, mut second) = (0_i32, 0_i32, 0_i32);
    let (secs_per_hour, secs_per_minute) = (SECS_PER_HOUR as i32, SECS_PER_MINUTE as i32);
    if read.ssss != 0 {
        hour = read.ssss / secs_per_hour;
        minute = read.ssss % secs_per_hour / secs_per_minute;
        second = read.ssss % secs_per_minute;
    }
    if read.ss != 0 {
        second = read.ss;
    }
    if read.mi != 0 {
        minute = read.mi;
    }
    if read.hh != 0 {
        hour = read.hh;
    }
    let half_day: i32 = HALF_DAY_HOURS as i32;
    if read.clock_12 {
        if hour < 1 || hour > half_day {
            return Err(format_error(format!(
                "hour \"{hour}\" is invalid for the 12-hour clock"
            )));
        }
        match (read.pm != 0, hour) {
            (true, hour_of_day) if hour_of_day < half_day => hour += half_day,
            (false, hour_of_day) if hour_of_day == half_day => hour = 0,
            _ => {}
        }
    }
    let (mut has_year, mut has_month, mut has_day) = (false, false, false);
    if read.year != 0 {
        if read.cc != 0 && read.yysz <= CENTURY_YEAR_DIGITS {
            if read.bc != 0 {
                read.cc = read.cc.wrapping_neg();
            }
            year = read.year % CENTURY_YEARS;
            year = match (year != 0, read.cc >= 0) {
                (true, true) => year.wrapping_add((read.cc - 1).wrapping_mul(CENTURY_YEARS)),
                (true, false) => (read.cc + 1)
                    .wrapping_mul(CENTURY_YEARS)
                    .wrapping_sub(year)
                    .wrapping_add(1),
                (false, true) => read.cc.wrapping_mul(CENTURY_YEARS),
                (false, false) => read.cc.wrapping_mul(CENTURY_YEARS).wrapping_add(1),
            };
        } else {
            year = read.year;
            if read.bc != 0 {
                year = year.wrapping_neg();
            }
            if year < 0 {
                year += 1;
            }
        }
        has_year = true;
    } else if read.cc != 0 {
        if read.bc != 0 {
            read.cc = read.cc.wrapping_neg();
        }
        year = match read.cc >= 0 {
            true => (read.cc - 1).wrapping_mul(CENTURY_YEARS).wrapping_add(1),
            false => read.cc.wrapping_mul(CENTURY_YEARS).wrapping_add(1),
        };
        has_year = true;
    }
    let week: i32 = DAYS_PER_WEEK;
    if read.ww != 0 {
        read.ddd = (read.ww - 1).wrapping_mul(week).wrapping_add(1);
    }
    if read.w != 0 {
        read.dd = (read.w - 1).wrapping_mul(week).wrapping_add(1);
    }
    if read.dd != 0 {
        day = read.dd;
        has_day = true;
    }
    if read.mm != 0 {
        month = read.mm;
        has_month = true;
    }
    if read.ddd != 0 && (month <= 1 || day <= 1) {
        if year == 0 && read.bc == 0 {
            return Err(format_error(
                "cannot calculate day of year without year information".to_owned(),
            ));
        }
        let sums: &[i32; 13] = &YEAR_SUMS[leap(year)];
        let found: usize = (1..sums.len())
            .find(|each| read.ddd <= sums[*each])
            .unwrap_or(sums.len());
        if month <= 1 {
            month = i32::try_from(found).unwrap_or_default();
        }
        if day <= 1 {
            day = read.ddd.wrapping_sub(sums[found - 1]);
        }
        has_month = true;
        has_day = true;
    }
    let micros: i64 = i64::from(read.ms.wrapping_mul(1_000)) + i64::from(read.us);
    let months: i32 = MONTHS_PER_YEAR as i32;
    let month_wrong: bool = has_month && (month < 1 || month > months);
    let day_wrong: bool =
        has_day && (day < 1 || day > MONTH_DAYS[1].iter().copied().max().unwrap_or_default());
    let month_day_wrong: bool = !month_wrong
        && has_year
        && has_month
        && has_day
        && day > MONTH_DAYS[leap(year)][usize::try_from(month - 1).unwrap_or_default()];
    let clock_wrong: bool = !(0..HOURS_PER_DAY as i32).contains(&hour)
        || !(0..MINUTES_PER_HOUR as i32).contains(&minute)
        || !(0..secs_per_minute).contains(&second)
        || !(0..USECS_PER_SEC).contains(&micros);
    if month_wrong || day_wrong || month_day_wrong || clock_wrong {
        return Err(field_overflow(text));
    }
    Ok(ReadFields {
        year: i64::from(year),
        month: i64::from(month),
        day: i64::from(day),
        hour: i64::from(hour),
        minute: i64::from(minute),
        second: i64::from(second),
        micros,
        precision: u32::try_from(read.ff).unwrap_or_default(),
    })
}
