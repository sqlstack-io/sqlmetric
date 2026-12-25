//! `numeric_from_text`: text read as a `numeric`, as PostgreSQL 17's `numeric_in` reads it.

use crate::errors::EngineError;
use crate::values::_helpers::text::numeric_input::{
    decimal_numeric, invalid_numeric, non_decimal_integer, special_numeric,
};
use crate::values::models::Numeric;

/// `text` as a `numeric`: surrounding white space, a sign, decimal digits with `_` between them, a point and an exponent, or `0x`, `0o` and `0b` integers; `NaN` and `Infinity` or `inf` in any case. Anything else is refused with 22P02.
pub(crate) fn numeric_from_text(text: &str) -> Result<Numeric, EngineError> {
    let trimmed: &str = text.trim_matches(|c: char| c.is_ascii_whitespace());
    if let Some(special) = special_numeric(trimmed) {
        return Ok(special);
    }
    let (negative, unsigned): (bool, &str) = match trimmed.as_bytes().first() {
        Some(b'-') => (true, &trimmed[1..]),
        Some(b'+') => (false, &trimmed[1..]),
        _ => (false, trimmed),
    };
    let (digits, scale) = match non_decimal_integer(unsigned) {
        Some(Some(digits)) => (digits, 0),
        Some(None) => return Err(invalid_numeric(text)),
        None => decimal_numeric(unsigned, text)?,
    };
    Ok(Numeric::Finite {
        digits: match negative {
            true => -digits,
            false => digits,
        },
        scale,
    })
}
