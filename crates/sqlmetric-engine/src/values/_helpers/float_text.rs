//! A float written as PostgreSQL 17's `float8out` and `float4out` write it for the session's `extra_float_digits`.

use crate::constants::{
    DOUBLE_DIGITS, EXPONENT_BELOW, LEAST_FLOAT_DIGITS, SHORTEST_FLOAT_DIGITS, SINGLE_DIGITS,
};

/// `value`, a float4 when `single`, written for an `extra_float_digits` of `digits`: its shortest exact form from 1, and rounded to `DBL_DIG` or `FLT_DIG` plus `digits` significant digits below it; `NaN`, `Infinity` and `-Infinity` by name.
pub(crate) fn float_text(value: f64, single: bool, digits: i8) -> String {
    if value.is_nan() {
        return "NaN".to_owned();
    }
    if value.is_infinite() {
        return match value.is_sign_negative() {
            true => "-Infinity".to_owned(),
            false => "Infinity".to_owned(),
        };
    }
    let float_digits: i32 = match single {
        true => SINGLE_DIGITS,
        false => DOUBLE_DIGITS,
    };
    if digits < SHORTEST_FLOAT_DIGITS {
        return rounded(
            value,
            (float_digits + i32::from(digits)).max(LEAST_FLOAT_DIGITS),
        );
    }
    match single {
        true => {
            let narrow: f32 = value as f32;
            shortest(&format!("{narrow:e}"), format!("{narrow}"), float_digits)
        }
        false => shortest(&format!("{value:e}"), format!("{value}"), float_digits),
    }
}

/// A float's shortest digits, given as Rust's `scientific` and `fixed` forms of them: fixed, unless its decimal exponent is below -4 or from `exponent_from`, when it takes an exponent with a sign and at least two digits, as in `1e+20` and `1e-07`.
fn shortest(scientific: &str, fixed: String, exponent_from: i32) -> String {
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return fixed;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return fixed;
    };
    if exponent >= EXPONENT_BELOW && exponent < exponent_from {
        return fixed;
    }
    let sign: char = match exponent.is_negative() {
        true => '-',
        false => '+',
    };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// `value` rounded to `precision` significant digits, as C's `%g` writes it: fixed, unless its decimal exponent once rounded is below -4 or from `precision`, without trailing zeros.
fn rounded(value: f64, precision: i32) -> String {
    let Ok(decimals) = usize::try_from(precision - 1) else {
        return format!("{value}");
    };
    let scientific: String = format!("{value:.decimals$e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    if exponent >= EXPONENT_BELOW && exponent < precision {
        let Ok(decimals) = usize::try_from(precision - 1 - exponent) else {
            return scientific;
        };
        return without_trailing_zeros(&format!("{value:.decimals$}")).to_owned();
    }
    let sign: char = match exponent.is_negative() {
        true => '-',
        false => '+',
    };
    format!(
        "{}e{sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.unsigned_abs()
    )
}

/// `number` without the zeros that end its fraction, nor its decimal point when only zeros follow it.
fn without_trailing_zeros(number: &str) -> &str {
    match number.contains('.') {
        true => number.trim_end_matches('0').trim_end_matches('.'),
        false => number,
    }
}
