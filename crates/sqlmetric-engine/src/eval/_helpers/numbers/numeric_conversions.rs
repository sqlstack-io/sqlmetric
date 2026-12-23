//! A `numeric` cast to and from integers and floats, and to a `numeric(p, s)` type modifier, as PostgreSQL 17 casts them.

use num_bigint::{BigInt, Sign};

use crate::constants::{FEATURE_NOT_SUPPORTED, NUMERIC_VALUE_OUT_OF_RANGE, VARHDRSZ};
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::numeric_arithmetic::numeric_round;
use crate::values::main::numeric_from_text::numeric_from_text;
use crate::values::main::numeric_text::numeric_text;
use crate::values::main::typmod_precision_scale::typmod_precision_scale;
use crate::values::models::Numeric;

/// `value` as a whole number, `type_name` naming the integer type, rounded half away from zero: refused with 0A000 for NaN or an infinity, and with 22003 when outside `min..=max`.
pub(crate) fn numeric_to_integer(
    value: &Numeric,
    type_name: &str,
    min: i64,
    max: i64,
) -> Result<i64, EngineError> {
    let digits: BigInt = match numeric_round(value, 0) {
        Numeric::Finite { digits, .. } => digits,
        Numeric::NaN => {
            return Err(EngineError::new(
                FEATURE_NOT_SUPPORTED,
                format!("cannot convert NaN to {type_name}"),
            ));
        }
        _ => {
            return Err(EngineError::new(
                FEATURE_NOT_SUPPORTED,
                format!("cannot convert infinity to {type_name}"),
            ));
        }
    };
    match i64::try_from(digits) {
        Ok(whole) if (min..=max).contains(&whole) => Ok(whole),
        _ => Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!("{type_name} out of range"),
        )),
    }
}

/// `value` as a float, `type_name` naming the float type and `read` reading text at its precision: read from its text, as `float8in` and `float4in` read it, refused with 22003 when a finite value reads as zero or infinite.
pub(crate) fn numeric_to_float(
    value: &Numeric,
    type_name: &str,
    read: fn(&str) -> f64,
) -> Result<f64, EngineError> {
    match value {
        Numeric::NaN => Ok(f64::NAN),
        Numeric::PositiveInfinity => Ok(f64::INFINITY),
        Numeric::NegativeInfinity => Ok(f64::NEG_INFINITY),
        Numeric::Finite { digits, .. } => {
            let text: String = numeric_text(value);
            let read: f64 = read(&text);
            let zero: bool = read.classify() == std::num::FpCategory::Zero;
            match read.is_infinite() || (zero && digits.sign() != Sign::NoSign) {
                true => Err(EngineError::new(
                    NUMERIC_VALUE_OUT_OF_RANGE,
                    format!("\"{text}\" is out of range for type {type_name}"),
                )),
                false => Ok(read),
            }
        }
    }
}

/// `value`, a float, as a `numeric`: written with `digits` significant digits, as PostgreSQL's `%.*g` writes it, then read; NaN and the infinities as themselves.
pub(crate) fn numeric_from_float(value: f64, digits: usize) -> Numeric {
    match value {
        value if value.is_nan() => Numeric::NaN,
        f64::INFINITY => Numeric::PositiveInfinity,
        f64::NEG_INFINITY => Numeric::NegativeInfinity,
        value => {
            let text: String = format!("{value:.precision$e}", precision = digits - 1);
            let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
            let mantissa: &str = match mantissa.contains('.') {
                true => mantissa.trim_end_matches('0').trim_end_matches('.'),
                false => mantissa,
            };
            numeric_from_text(&format!("{mantissa}e{exponent}")).unwrap_or(Numeric::NaN)
        }
    }
}

/// `value`, a whole number, as a `numeric` with no places.
pub(crate) fn numeric_from_integer(value: i64) -> Numeric {
    Numeric::Finite {
        digits: BigInt::from(value),
        scale: 0,
    }
}

/// `value` held by a `numeric` of `typmod`, none meaning any: rounded half away from zero to its scale, and refused with 22003 when it has more integer digits than its precision leaves or is infinite.
pub(crate) fn numeric_with_typmod(value: Numeric, typmod: i32) -> Result<Numeric, EngineError> {
    if typmod < VARHDRSZ {
        return Ok(value);
    }
    let (precision, scale): (i32, i32) = typmod_precision_scale(typmod);
    let overflow = || EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "numeric field overflow");
    match numeric_round(&value, i64::from(scale)) {
        Numeric::NaN => Ok(Numeric::NaN),
        Numeric::Finite {
            digits,
            scale: kept,
        } => {
            let limit: u32 =
                u32::try_from(precision - scale + i32::try_from(kept).unwrap_or(0)).unwrap_or(0);
            match *digits.magnitude() >= *BigInt::from(10).pow(limit).magnitude() {
                true => Err(overflow()),
                false => Ok(Numeric::Finite {
                    digits,
                    scale: kept,
                }),
            }
        }
        _ => Err(overflow()),
    }
}
