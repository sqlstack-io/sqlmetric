//! Text read as a `boolean`, an integer or a float, as PostgreSQL 17's `boolin`, `int4in` and `float8in` read it.

use crate::constants::{
    FALSE_DIGIT, INVALID_TEXT_REPRESENTATION, NUMERIC_VALUE_OUT_OF_RANGE, TRUE_DIGIT,
};
use num_bigint::BigInt;

use crate::errors::EngineError;
use crate::values::_helpers::temporal_text::{TextFailure, temporal_from_text};
use crate::values::main::numeric_from_text::numeric_from_text;
use crate::values::models::{PgType, Session, Value};

/// PostgreSQL's refusal of `text` as a value of `type_name`.
pub(crate) fn invalid_input(type_name: &str, text: &str) -> EngineError {
    EngineError::new(
        INVALID_TEXT_REPRESENTATION,
        format!("invalid input syntax for type {type_name}: \"{text}\""),
    )
}

/// `text` as a `boolean`: `true`, `yes`, `on` or `1`, or `false`, `no`, `off` or `0`, in any case, any unambiguous prefix of the words, with white space around it.
pub(crate) fn bool_from_text(text: &str) -> Result<bool, EngineError> {
    let word: String = text
        .trim_matches(|c: char| c.is_ascii_whitespace())
        .to_ascii_lowercase();
    let starts = |full: &str, least: usize| word.len() >= least && full.starts_with(word.as_str());
    match () {
        () if starts("true", 1) || starts("yes", 1) || starts("on", 2) || word == TRUE_DIGIT => {
            Ok(true)
        }
        () if starts("false", 1) || starts("no", 1) || starts("off", 2) || word == FALSE_DIGIT => {
            Ok(false)
        }
        () => Err(invalid_input("boolean", text)),
    }
}

/// `text` as an integer between `min` and `max`, `type_name` naming its type: white space around a sign and decimal digits with single `_`s between them, or `0x`, `0o` or `0b` digits, which may start with one `_`; refused with 22P02 when it is not one, and with 22003 when it is outside the range.
pub(crate) fn integer_from_text(
    text: &str,
    type_name: &str,
    min: i64,
    max: i64,
) -> Result<i64, EngineError> {
    let trimmed: &str = text.trim_matches(|c: char| c.is_ascii_whitespace());
    let (negative, unsigned): (bool, &str) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let lowered: String = unsigned.get(..2).unwrap_or_default().to_ascii_lowercase();
    let (radix, digits): (u32, &str) = match lowered.as_str() {
        "0x" => (16, &unsigned[2..]),
        "0o" => (8, &unsigned[2..]),
        "0b" => (2, &unsigned[2..]),
        _ => (10, unsigned),
    };
    let prefixed: bool = digits.len() != unsigned.len();
    let valid: bool = !digits.is_empty()
        && (prefixed || !digits.starts_with('_'))
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.chars().all(|c| c == '_' || c.is_digit(radix));
    if !valid {
        return Err(invalid_input(type_name, text));
    }
    let magnitude: BigInt = BigInt::parse_bytes(digits.replace('_', "").as_bytes(), radix)
        .ok_or_else(|| invalid_input(type_name, text))?;
    let value: BigInt = match negative {
        true => -magnitude,
        false => magnitude,
    };
    match i64::try_from(value) {
        Ok(value) if (min..=max).contains(&value) => Ok(value),
        _ => Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!("value \"{text}\" is out of range for type {type_name}"),
        )),
    }
}

/// `text` as a float, `type_name` naming its type and `read` reading it at the type's precision: white space around a decimal number or `NaN`, `Infinity` or `inf`, in any case; refused with 22P02 when it is not one, and with 22003 when a finite number reads as zero or infinite.
pub(crate) fn float_from_text(
    text: &str,
    type_name: &str,
    read: fn(&str) -> Result<f64, std::num::ParseFloatError>,
) -> Result<f64, EngineError> {
    let trimmed: &str = text.trim_matches(|c: char| c.is_ascii_whitespace());
    let lowered: String = trimmed.to_ascii_lowercase();
    let unsigned: &str = lowered.trim_start_matches(['+', '-']);
    let named: bool = matches!(unsigned, "nan" | "inf" | "infinity");
    let decimal: bool = !unsigned.is_empty()
        && unsigned
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | 'e' | '+' | '-'))
        && unsigned.chars().any(|c| c.is_ascii_digit());
    if !(named || decimal) || lowered.starts_with("+-") || lowered.starts_with("-+") {
        return Err(invalid_input(type_name, text));
    }
    let value: f64 = read(trimmed).map_err(|_| invalid_input(type_name, text))?;
    let mantissa: &str = unsigned.split('e').next().unwrap_or_default();
    let lost: bool = decimal
        && (value.is_infinite()
            || (value == f64::default() && mantissa.chars().any(|c| matches!(c, '1'..='9'))));
    match lost {
        true => Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!("\"{trimmed}\" is out of range for type {type_name}"),
        )),
        false => Ok(value),
    }
}

/// `text` read as a value of `pg_type` in `session`: PostgreSQL's refusal when the type's input function refuses it, none for a date or time in a form the engine does not read; `Text` and `Unknown` take it as it is.
pub(crate) fn typed_from_text(
    text: &str,
    pg_type: PgType,
    session: &Session,
) -> Result<Value, TextFailure> {
    let refused = |result: Result<Value, EngineError>| result.map_err(Some);
    match pg_type {
        PgType::Bool => refused(bool_from_text(text).map(Value::Bool)),
        PgType::Int2 => refused(
            integer_from_text(text, "smallint", i16::MIN.into(), i16::MAX.into())
                .map(|value| Value::Int2(i16::try_from(value).unwrap_or_default())),
        ),
        PgType::Int4 => refused(
            integer_from_text(text, "integer", i32::MIN.into(), i32::MAX.into())
                .map(|value| Value::Int4(i32::try_from(value).unwrap_or_default())),
        ),
        PgType::Int8 => {
            refused(integer_from_text(text, "bigint", i64::MIN, i64::MAX).map(Value::Int8))
        }
        PgType::Float4 => refused(
            float_from_text(text, "real", |text| text.parse::<f32>().map(f64::from))
                .map(|value| Value::Float4(value as f32)),
        ),
        PgType::Float8 => refused(
            float_from_text(text, "double precision", |text| text.parse::<f64>())
                .map(Value::Float8),
        ),
        PgType::Numeric => refused(numeric_from_text(text).map(Value::Numeric)),
        PgType::Text | PgType::Unknown => Ok(Value::Text(text.to_owned())),
        PgType::Date
        | PgType::Time
        | PgType::Timestamp
        | PgType::TimestampTz
        | PgType::Interval => temporal_from_text(text, pg_type, session),
    }
}
