//! `to_char(date or timestamp, pattern)` with PostgreSQL's template patterns, where DataFusion's own reads chrono's format strings and writes PostgreSQL's, such as `YYYY-MM-DD`, back unchanged.

use std::sync::Arc;

use chrono::{DateTime, Datelike, NaiveDateTime, Timelike};
use datafusion::arrow::array::{
    Array, ArrayRef, StringArray, StringBuilder, TimestampMicrosecondArray,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, TimeUnit};
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::logical_expr::{
    ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
};

use crate::dev::constants::{
    BACKSLASH, DATE_PATTERNS, DAY_NAMES, FILL_MODE, FULL_YEAR_DIGITS, IGNORED_MODIFIERS,
    JULIAN_DAY_BEFORE_CE, MONTH_NAMES, NAME_WIDTH, NOON, ORDINAL_SUFFIXES, QUOTE, ROMAN_MONTHS,
    ROMAN_WIDTH,
};
use crate::dev::models::{DateField, LetterCase};

/// `to_char` of a date, a timestamp or a timestamp with time zone and a pattern, written as PostgreSQL 17 writes it with every template pattern it has for dates: names padded to nine characters, numbers to their width, `FM` dropping both, `TH` adding an ordinal ending, and double-quoted text written as is. A timestamp with time zone is written in UTC, the zone `sqlmetric dev` answers every session in. A NULL date or pattern answers NULL. A time or a duration goes to DataFusion's `to_char`, `original`, as before, and keeps its chrono patterns, where PostgreSQL reads one as an interval.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct PostgresToChar {
    pub(crate) signature: Signature,
    pub(crate) original: Arc<ScalarUDF>,
}

impl ScalarUDFImpl for PostgresToChar {
    fn name(&self) -> &str {
        "to_char"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        match arg_types.first() {
            Some(read) if written_as_date(read) => Ok(DataType::Utf8),
            Some(read) => self.original.return_type(&[read.clone(), DataType::Utf8]),
            None => Err(DataFusionError::Plan(
                "to_char takes a date or a timestamp and a pattern".to_owned(),
            )),
        }
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        if !written_as_date(&args.args[0].data_type()) {
            let mut args: ScalarFunctionArgs = args;
            args.args[1] = args.args[1].cast_to(&DataType::Utf8, None)?;
            return self.original.invoke_with_args(args);
        }
        let scalar: bool = args
            .args
            .iter()
            .all(|argument: &ColumnarValue| matches!(argument, ColumnarValue::Scalar(_)));
        let columns: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let zone: Option<Arc<str>> = match columns[0].data_type() {
            DataType::Timestamp(_, zone) => zone.clone(),
            _ => None,
        };
        let zoned: bool = zone.is_some();
        let instants: ArrayRef = cast(
            &columns[0],
            &DataType::Timestamp(TimeUnit::Microsecond, zone),
        )?;
        let patterns: ArrayRef = cast(&columns[1], &DataType::Utf8)?;
        let (Some(instants), Some(patterns)) = (
            instants
                .as_any()
                .downcast_ref::<TimestampMicrosecondArray>(),
            patterns.as_any().downcast_ref::<StringArray>(),
        ) else {
            return Err(DataFusionError::Internal(
                "to_char expects a timestamp and a pattern".to_owned(),
            ));
        };
        let mut written: StringBuilder = StringBuilder::new();
        for (instant, pattern) in instants.iter().zip(patterns.iter()) {
            let (Some(instant), Some(pattern)) = (instant, pattern) else {
                written.append_null();
                continue;
            };
            let at: NaiveDateTime = DateTime::from_timestamp_micros(instant)
                .ok_or_else(|| {
                    DataFusionError::Execution("timestamp out of range for to_char".to_owned())
                })?
                .naive_utc();
            written.append_value(date_text(&at, pattern, zoned));
        }
        let written: ArrayRef = Arc::new(written.finish());
        Ok(if scalar {
            ColumnarValue::Scalar(ScalarValue::try_from_array(&written, 0)?)
        } else {
            ColumnarValue::Array(written)
        })
    }
}

/// Whether `to_char` writes a value of `read` with PostgreSQL's patterns: a date or a timestamp, or NULL.
fn written_as_date(read: &DataType) -> bool {
    matches!(
        read,
        DataType::Date32 | DataType::Date64 | DataType::Timestamp(_, _) | DataType::Null
    )
}

/// `at` written with `pattern`'s template patterns, each other character as is; `zoned` when `at` is a timestamp with time zone, which `TZ` names.
fn date_text(at: &NaiveDateTime, pattern: &str, zoned: bool) -> String {
    let mut text: String = String::new();
    let mut rest: &str = pattern;
    let mut fill: bool = false;
    while !rest.is_empty() {
        if let Some(after) = after_any(rest, &FILL_MODE) {
            fill = true;
            rest = after;
            continue;
        }
        if let Some(after) = after_any(rest, &IGNORED_MODIFIERS) {
            rest = after;
            continue;
        }
        let Some((name, field)) = DATE_PATTERNS
            .iter()
            .find(|(name, _)| rest.starts_with(name))
        else {
            let (written, after) = literal(rest);
            text.push_str(&written);
            rest = after;
            continue;
        };
        rest = &rest[name.len()..];
        let (value, number) = field_text(at, *field, fill, zoned);
        text.push_str(&value);
        fill = false;
        if let (Some(number), Some(after)) = (number, after_any(rest, &ORDINAL_SUFFIXES)) {
            let ending: &str = ordinal(number);
            text.push_str(&if rest.starts_with(ORDINAL_SUFFIXES[0]) {
                ending.to_ascii_uppercase()
            } else {
                ending.to_owned()
            });
            rest = after;
        }
    }
    text
}

/// `rest` after whichever of `prefixes` it starts with.
fn after_any<'a>(rest: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    prefixes
        .iter()
        .find_map(|prefix: &&str| rest.strip_prefix(*prefix))
}

/// The text `rest` starts with, and what follows it: a double-quoted string without its quotes, where a backslash writes the character after it, a `\"` outside one as a quote, or one character.
fn literal(rest: &str) -> (String, &str) {
    if let Some(quoted) = rest.strip_prefix(QUOTE) {
        let mut text: String = String::new();
        let mut characters = quoted.char_indices();
        while let Some((index, character)) = characters.next() {
            if character == QUOTE {
                return (text, &quoted[index + QUOTE.len_utf8()..]);
            }
            if character == BACKSLASH {
                if let Some((_, escaped)) = characters.next() {
                    text.push(escaped);
                }
                continue;
            }
            text.push(character);
        }
        return (text, "");
    }
    let mut characters = rest.chars();
    let Some(first) = characters.next() else {
        return (String::new(), rest);
    };
    let after: &str = characters.as_str();
    if first == BACKSLASH && after.starts_with(QUOTE) {
        return (QUOTE.to_string(), &after[QUOTE.len_utf8()..]);
    }
    (first.to_string(), after)
}

/// What `field` writes for `at`, and the number it writes, which `TH` can follow; `fill` drops leading zeros and the spaces after a name.
fn field_text(
    at: &NaiveDateTime,
    field: DateField,
    fill: bool,
    zoned: bool,
) -> (String, Option<i64>) {
    let year: i64 = i64::from(at.year());
    let year: i64 = if year <= 0 { 1 - year } else { year };
    let iso_year: i64 = i64::from(at.iso_week().year());
    let micros: i64 = i64::from(at.nanosecond() / 1_000);
    let month: usize = at.month0() as usize;
    let weekday: usize = at.weekday().num_days_from_sunday() as usize;
    let number = |value: i64, width: u32| (padded(value, width, fill), Some(value));
    match field {
        DateField::Hour24 => number(i64::from(at.hour()), 2),
        DateField::Hour12 => number(i64::from((at.hour() + 11) % 12 + 1), 2),
        DateField::Minute => number(i64::from(at.minute()), 2),
        DateField::Second => number(i64::from(at.second()), 2),
        DateField::Millisecond => number(micros / 1_000, 3),
        DateField::Microsecond => number(micros, 6),
        DateField::Fraction(digits) => number(micros / 10_i64.pow(6 - digits), digits),
        DateField::SecondsOfDay => number(i64::from(at.num_seconds_from_midnight()), 0),
        DateField::Meridiem(case, periods) => (
            marker(if at.hour() < NOON { "AM" } else { "PM" }, case, periods),
            None,
        ),
        DateField::Era(case, periods) => (
            marker(if at.year() > 0 { "AD" } else { "BC" }, case, periods),
            None,
        ),
        DateField::YearWithComma => (format!("{},{:03}", year / 1_000, year % 1_000), Some(year)),
        DateField::Year(digits) => number(last_digits(year, digits), digits),
        DateField::IsoYear(digits) => number(last_digits(iso_year, digits), digits),
        DateField::MonthName(case) => (named(MONTH_NAMES[month], case, NAME_WIDTH, fill), None),
        DateField::MonthAbbreviation(case) => {
            (named(&MONTH_NAMES[month][..3], case, 0, fill), None)
        }
        DateField::Month => number(i64::from(at.month()), 2),
        DateField::RomanMonth(case) => (named(ROMAN_MONTHS[month], case, ROMAN_WIDTH, fill), None),
        DateField::DayName(case) => (named(DAY_NAMES[weekday], case, NAME_WIDTH, fill), None),
        DateField::DayAbbreviation(case) => (named(&DAY_NAMES[weekday][..3], case, 0, fill), None),
        DateField::DayOfYear => number(i64::from(at.ordinal()), 3),
        DateField::DayOfMonth => number(i64::from(at.day()), 2),
        DateField::DayOfWeek => number(weekday as i64 + 1, 1),
        DateField::IsoDayOfWeek => number(i64::from(at.weekday().number_from_monday()), 1),
        DateField::IsoDayOfYear => number(
            i64::from((at.iso_week().week() - 1) * 7 + at.weekday().number_from_monday()),
            3,
        ),
        DateField::WeekOfYear => number(i64::from((at.ordinal() - 1) / 7 + 1), 2),
        DateField::WeekOfMonth => number(i64::from((at.day() - 1) / 7 + 1), 1),
        DateField::IsoWeek => number(i64::from(at.iso_week().week()), 2),
        DateField::Century => number((year + 99) / 100, 2),
        DateField::JulianDay => number(i64::from(at.num_days_from_ce()) + JULIAN_DAY_BEFORE_CE, 0),
        DateField::Quarter => number(i64::from(at.month0() / 3 + 1), 1),
        DateField::Zone(case) => (
            if zoned {
                cased("UTC", case)
            } else {
                String::new()
            },
            None,
        ),
        DateField::Offset | DateField::OffsetHours => ("+00".to_owned(), None),
        DateField::OffsetMinutes => ("00".to_owned(), None),
    }
}

/// `value`'s last `digits` digits, or all of a four-digit year's.
fn last_digits(value: i64, digits: u32) -> i64 {
    if digits >= FULL_YEAR_DIGITS {
        value
    } else {
        value % 10_i64.pow(digits)
    }
}

/// `value` with leading zeros to `width` digits, or without when `fill`.
fn padded(value: i64, width: u32, fill: bool) -> String {
    if fill {
        value.to_string()
    } else {
        format!("{value:0width$}", width = width as usize)
    }
}

/// `name` in `case`, followed by spaces to `width` characters unless `fill`.
fn named(name: &str, case: LetterCase, width: usize, fill: bool) -> String {
    let name: String = cased(name, case);
    if fill {
        name
    } else {
        format!("{name:<width$}")
    }
}

/// `marker`, `AM` or `AD`, in `case`, with a period after each letter when `periods`.
fn marker(marker: &str, case: LetterCase, periods: bool) -> String {
    let marker: String = cased(marker, case);
    if !periods {
        return marker;
    }
    marker
        .chars()
        .flat_map(|letter: char| [letter, '.'])
        .collect()
}

/// `text`, written with a capital first letter, in `case`.
fn cased(text: &str, case: LetterCase) -> String {
    match case {
        LetterCase::Upper => text.to_ascii_uppercase(),
        LetterCase::Title => text.to_owned(),
        LetterCase::Lower => text.to_ascii_lowercase(),
    }
}

/// The ordinal ending of `number`: `st`, `nd` or `rd` after 1, 2 or 3, except in 11 to 13, and `th` otherwise.
fn ordinal(number: i64) -> &'static str {
    match (number % 100, number % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    }
}
