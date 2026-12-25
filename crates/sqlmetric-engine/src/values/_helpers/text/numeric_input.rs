//! The pieces of text PostgreSQL 17's `numeric_in` reads: the special values, `0x`, `0o` and `0b` integers, and decimal digits with a point and an exponent.

use num_bigint::BigInt;

use crate::constants::{
    INVALID_TEXT_REPRESENTATION, NUMERIC_MAX_PRECISION, NUMERIC_VALUE_OUT_OF_RANGE,
};
use crate::errors::EngineError;
use crate::values::models::Numeric;

/// PostgreSQL's refusal of `text` as a `numeric`.
pub(crate) fn invalid_numeric(text: &str) -> EngineError {
    EngineError::new(
        INVALID_TEXT_REPRESENTATION,
        format!("invalid input syntax for type numeric: \"{text}\""),
    )
}

/// `NaN`, `Infinity` or `-Infinity` when `trimmed` names one in any case, `inf` for `Infinity`; none for anything else.
pub(crate) fn special_numeric(trimmed: &str) -> Option<Numeric> {
    match trimmed.to_ascii_lowercase().as_str() {
        "nan" => Some(Numeric::NaN),
        "infinity" | "+infinity" | "inf" | "+inf" => Some(Numeric::PositiveInfinity),
        "-infinity" | "-inf" => Some(Numeric::NegativeInfinity),
        _ => None,
    }
}

/// `unsigned`, decimal digits with `_` between them, a point and an exponent, as its digits and scale; refused as `text` with 22P02 when it is not one, and with 22003 when its exponent is beyond what a `numeric` holds.
pub(crate) fn decimal_numeric(unsigned: &str, text: &str) -> Result<(BigInt, u32), EngineError> {
    let (mantissa, exponent): (&str, i64) = match unsigned.find(['e', 'E']) {
        Some(at) => (
            &unsigned[..at],
            exponent_value(&unsigned[at + 1..]).ok_or_else(|| invalid_numeric(text))?,
        ),
        None => (unsigned, 0),
    };
    let (whole, fraction): (&str, &str) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let (whole, fraction): (String, String) = (
        underscored_digits(whole).ok_or_else(|| invalid_numeric(text))?,
        underscored_digits(fraction).ok_or_else(|| invalid_numeric(text))?,
    );
    if whole.is_empty() && fraction.is_empty() {
        return Err(invalid_numeric(text));
    }
    if exponent.abs() > i64::from(NUMERIC_MAX_PRECISION) * 2 {
        return Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "value overflows numeric format",
        ));
    }
    let places: i64 = i64::try_from(fraction.len()).unwrap_or(i64::MAX) - exponent;
    let mut digits: BigInt = format!("{whole}{fraction}")
        .parse::<BigInt>()
        .map_err(|_| invalid_numeric(text))?;
    let scale: u32 = match u32::try_from(places) {
        Ok(scale) => scale,
        Err(_) => {
            digits *= BigInt::from(10).pow(u32::try_from(-places).unwrap_or(0));
            0
        }
    };
    Ok((digits, scale))
}

/// `text` as a `0x`, `0o` or `0b` integer's digits, which may start with one `_` after the prefix: none when it has no such prefix, and `Some(None)` when its digits are not ones the base takes.
pub(crate) fn non_decimal_integer(text: &str) -> Option<Option<BigInt>> {
    let lowered: String = text.get(..2)?.to_ascii_lowercase();
    let radix: u32 = match lowered.as_str() {
        "0x" => 16,
        "0o" => 8,
        "0b" => 2,
        _ => return None,
    };
    let digits: &str = &text[2..];
    let valid: bool = !digits.is_empty()
        && !digits.ends_with('_')
        && !digits.contains("__")
        && digits.chars().all(|c| c == '_' || c.is_digit(radix));
    Some(
        valid
            .then(|| BigInt::parse_bytes(digits.replace('_', "").as_bytes(), radix))
            .flatten(),
    )
}

/// The digits of `text`, a run of decimal digits with single `_`s between them; empty for empty text, none for anything else.
fn underscored_digits(text: &str) -> Option<String> {
    let valid: bool = !text.starts_with('_')
        && !text.ends_with('_')
        && !text.contains("__")
        && text.chars().all(|c| c.is_ascii_digit() || c == '_');
    valid.then(|| text.replace('_', ""))
}

/// An exponent's text, a sign and decimal digits, as a number; none when it is not one.
fn exponent_value(text: &str) -> Option<i64> {
    let (negative, digits): (bool, &str) = match text.as_bytes().first() {
        Some(b'-') => (true, &text[1..]),
        Some(b'+') => (false, &text[1..]),
        _ => (false, text),
    };
    let digits: String = underscored_digits(digits).filter(|digits| !digits.is_empty())?;
    let value: i64 = digits.parse::<i64>().unwrap_or(i64::MAX / 2);
    Some(match negative {
        true => -value,
        false => value,
    })
}
