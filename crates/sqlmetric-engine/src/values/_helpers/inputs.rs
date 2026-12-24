//! Text read as a `boolean`, an integer, a float, an `oid`, a `"char"` or a `name`, as PostgreSQL 17's `boolin`, `int4in`, `float8in`, `oidin`, `charin` and `namein` read it.

use crate::constants::{
    C_SPACES, FALSE_DIGIT, HEX_PREFIX_BYTES, INVALID_TEXT_REPRESENTATION, NAME_BYTES,
    NUMERIC_VALUE_OUT_OF_RANGE, TRUE_DIGIT,
};
use num_bigint::BigInt;

use crate::errors::EngineError;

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

/// `text` as an `oid`, as `oidin` reads it with C's `strtoul` in base 0: white space, a sign, then decimal digits, `0x` and hex digits, or `0` and octal digits, then only white space; a negative number is taken when it is a 32-bit integer's, as its unsigned bits, and so is a 64-bit number those bits sign-extend to. Refused with 22P02 when it is not one, and with 22003 when it is outside the range.
pub(crate) fn oid_from_text(text: &str) -> Result<u32, EngineError> {
    let out_of_range = || {
        EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!("value \"{text}\" is out of range for type oid"),
        )
    };
    let start: &str = text.trim_start_matches(|c: char| C_SPACES.contains(&c));
    let (negative, unsigned): (bool, &str) = match start.as_bytes().first() {
        Some(b'-') => (true, &start[1..]),
        Some(b'+') => (false, &start[1..]),
        _ => (false, start),
    };
    let hex: bool = unsigned.len() > HEX_PREFIX_BYTES
        && unsigned[..HEX_PREFIX_BYTES].eq_ignore_ascii_case("0x")
        && unsigned.as_bytes()[HEX_PREFIX_BYTES].is_ascii_hexdigit();
    let (radix, digits): (u32, &str) = match () {
        () if hex => (16, &unsigned[HEX_PREFIX_BYTES..]),
        () if unsigned.starts_with('0') => (8, unsigned),
        () => (10, unsigned),
    };
    let length: usize = digits
        .find(|c: char| !c.is_digit(radix))
        .unwrap_or(digits.len());
    let rest: &str = &digits[length..];
    if length == 0 || !rest.chars().all(|c| C_SPACES.contains(&c)) {
        return Err(invalid_input("oid", text));
    }
    let magnitude: u64 =
        u64::from_str_radix(&digits[..length], radix).map_err(|_| out_of_range())?;
    let converted: u64 = match negative {
        true => magnitude.wrapping_neg(),
        false => magnitude,
    };
    let bits: u32 = converted as u32;
    let sign_extended: u64 = i64::from(bits as i32) as u64;
    match converted == u64::from(bits) || converted == sign_extended {
        true => Ok(bits),
        false => Err(out_of_range()),
    }
}

/// `text` as a `"char"`, as `charin` reads it: `\` and three octal digits as their byte, else its first byte, 0 for none.
pub(crate) fn char_from_text(text: &str) -> u8 {
    let bytes: &[u8] = text.as_bytes();
    match bytes {
        [b'\\', high, middle, low]
            if [high, middle, low]
                .iter()
                .all(|b| (b'0'..=b'7').contains(b)) =>
        {
            ((high - b'0') << 6) + ((middle - b'0') << 3) + (low - b'0')
        }
        _ => bytes.first().copied().unwrap_or(0),
    }
}

/// `text` as a `name`, as `namein` reads it: cut to the longest whole characters within 63 bytes.
pub(crate) fn name_from_text(text: &str) -> String {
    let mut end: usize = text.len().min(NAME_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text[..end].to_owned()
}
