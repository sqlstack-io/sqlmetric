//! `numeric_text`: a `numeric` written as text, as PostgreSQL 17's `numeric_out` writes it.

use crate::values::models::Numeric;

/// `value` written as PostgreSQL writes a `numeric`: with exactly its scale's places, or `NaN`, `Infinity` or `-Infinity`.
pub(crate) fn numeric_text(value: &Numeric) -> String {
    match value {
        Numeric::NaN => "NaN".to_owned(),
        Numeric::PositiveInfinity => "Infinity".to_owned(),
        Numeric::NegativeInfinity => "-Infinity".to_owned(),
        Numeric::Finite { digits, scale } => {
            let places: usize = usize::try_from(*scale).unwrap_or(0);
            let magnitude: String = digits.magnitude().to_string();
            let padded: String = format!("{magnitude:0>width$}", width = places + 1);
            let (whole, fraction) = padded.split_at(padded.len() - places);
            let sign: &str = match digits.sign() {
                num_bigint::Sign::Minus => "-",
                _ => "",
            };
            match fraction.is_empty() {
                true => format!("{sign}{whole}"),
                false => format!("{sign}{whole}.{fraction}"),
            }
        }
    }
}
