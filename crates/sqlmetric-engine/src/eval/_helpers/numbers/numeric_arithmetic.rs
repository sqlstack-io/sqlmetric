//! PostgreSQL 17's `numeric` arithmetic, comparison and rounding, NaN and the infinities included.

use std::cmp::Ordering;

use num_bigint::{BigInt, Sign};

use crate::constants::{
    DEC_DIGITS, DIVISION_BY_ZERO, NUMERIC_MAX_DISPLAY_SCALE, NUMERIC_MAX_INTEGER_DIGITS,
    NUMERIC_MIN_SIG_DIGITS, NUMERIC_VALUE_OUT_OF_RANGE, ROUND_PLACES_MIN,
};
use crate::errors::EngineError;
use crate::values::models::Numeric;

/// How a `numeric` operation treats NaN and the infinities, as PostgreSQL's `numeric_add` and its siblings do: whether either side is NaN, and the sign of each side that is infinite.
enum Specials {
    Finite(BigInt, u32, BigInt, u32),
    NaN,
    Infinite(Option<Sign>, Option<Sign>),
}

/// The finite digits and scale of `value`, or the sign of its infinity.
fn finite(value: &Numeric) -> Result<(BigInt, u32), Option<Sign>> {
    match value {
        Numeric::Finite { digits, scale } => Ok((digits.clone(), *scale)),
        Numeric::PositiveInfinity => Err(Some(Sign::Plus)),
        Numeric::NegativeInfinity => Err(Some(Sign::Minus)),
        Numeric::NaN => Err(None),
    }
}

/// `left` and `right` as `Specials` sorts them.
fn specials(left: &Numeric, right: &Numeric) -> Specials {
    match (finite(left), finite(right)) {
        (Err(None), _) | (_, Err(None)) => Specials::NaN,
        (Ok((a, s)), Ok((b, t))) => Specials::Finite(a, s, b, t),
        (left, right) => Specials::Infinite(left.err().flatten(), right.err().flatten()),
    }
}

/// The infinity of `sign`.
fn infinity(sign: Sign) -> Numeric {
    match sign {
        Sign::Minus => Numeric::NegativeInfinity,
        _ => Numeric::PositiveInfinity,
    }
}

/// The sign of a finite operand that is not infinite.
fn sign_of(digits: &BigInt) -> Sign {
    digits.sign()
}

/// The product of two signs.
fn sign_product(left: Sign, right: Sign) -> Sign {
    match (left, right) {
        (Sign::NoSign, _) | (_, Sign::NoSign) => Sign::NoSign,
        (left, right) if left == right => Sign::Plus,
        _ => Sign::Minus,
    }
}

/// `digits` at `scale` places read at `wanted` places, which must be no fewer.
fn widened(digits: &BigInt, scale: u32, wanted: u32) -> BigInt {
    digits * BigInt::from(10).pow(wanted - scale)
}

/// A finite `numeric`.
fn number(digits: BigInt, scale: u32) -> Numeric {
    Numeric::Finite { digits, scale }
}

/// `left + right`, at the greater of their scales.
pub(crate) fn numeric_add(left: &Numeric, right: &Numeric) -> Numeric {
    match specials(left, right) {
        Specials::NaN => Numeric::NaN,
        Specials::Infinite(Some(a), Some(b)) if a != b => Numeric::NaN,
        Specials::Infinite(Some(sign), _) | Specials::Infinite(None, Some(sign)) => infinity(sign),
        Specials::Infinite(None, None) => Numeric::NaN,
        Specials::Finite(a, s, b, t) => {
            let scale: u32 = s.max(t);
            number(widened(&a, s, scale) + widened(&b, t, scale), scale)
        }
    }
}

/// `-value`.
pub(crate) fn numeric_negate(value: &Numeric) -> Numeric {
    match value {
        Numeric::Finite { digits, scale } => number(-digits, *scale),
        Numeric::PositiveInfinity => Numeric::NegativeInfinity,
        Numeric::NegativeInfinity => Numeric::PositiveInfinity,
        Numeric::NaN => Numeric::NaN,
    }
}

/// `left - right`, at the greater of their scales.
pub(crate) fn numeric_subtract(left: &Numeric, right: &Numeric) -> Numeric {
    numeric_add(left, &numeric_negate(right))
}

/// `left * right`, at the sum of their scales, rounded to at most `NUMERIC_MAX_DISPLAY_SCALE` places.
pub(crate) fn numeric_multiply(left: &Numeric, right: &Numeric) -> Numeric {
    match specials(left, right) {
        Specials::NaN => Numeric::NaN,
        Specials::Infinite(a, b) => {
            let sign: Sign = sign_product(
                a.unwrap_or_else(|| {
                    finite(left)
                        .map(|(d, _)| sign_of(&d))
                        .unwrap_or(Sign::NoSign)
                }),
                b.unwrap_or_else(|| {
                    finite(right)
                        .map(|(d, _)| sign_of(&d))
                        .unwrap_or(Sign::NoSign)
                }),
            );
            match sign {
                Sign::NoSign => Numeric::NaN,
                sign => infinity(sign),
            }
        }
        Specials::Finite(a, s, b, t) => {
            let scale: u32 = s + t;
            match scale > NUMERIC_MAX_DISPLAY_SCALE {
                true => number(
                    rounded(&(a * b), scale, i64::from(NUMERIC_MAX_DISPLAY_SCALE)),
                    NUMERIC_MAX_DISPLAY_SCALE,
                ),
                false => number(a * b, scale),
            }
        }
    }
}

/// The scale PostgreSQL's `select_div_scale` gives `dividend / divisor`: at least 16 significant digits, and no fewer places than either operand's scale.
pub(crate) fn division_scale(dividend: (&BigInt, u32), divisor: (&BigInt, u32)) -> u32 {
    let (dividend_weight, dividend_first) = leading_group(dividend.0, dividend.1);
    let (divisor_weight, divisor_first) = leading_group(divisor.0, divisor.1);
    let quotient_weight: i64 =
        dividend_weight - divisor_weight - i64::from(dividend_first <= divisor_first);
    let scale: i64 = (NUMERIC_MIN_SIG_DIGITS - quotient_weight * DEC_DIGITS)
        .max(i64::from(dividend.1))
        .max(i64::from(divisor.1))
        .max(0);
    u32::try_from(scale.min(i64::from(NUMERIC_MAX_DISPLAY_SCALE))).unwrap_or(0)
}

/// `left / right` at the scale `division_scale` picks, rounded half away from zero, as PostgreSQL's `div_var` rounds; a divisor of zero is refused with 22012.
pub(crate) fn numeric_divide(left: &Numeric, right: &Numeric) -> Result<Numeric, EngineError> {
    match specials(left, right) {
        Specials::NaN => Ok(Numeric::NaN),
        Specials::Infinite(Some(_), Some(_)) => Ok(Numeric::NaN),
        Specials::Infinite(None, Some(_)) => Ok(number(BigInt::ZERO, 0)),
        Specials::Infinite(Some(sign), None) => {
            let divisor: Sign = finite(right)
                .map(|(d, _)| sign_of(&d))
                .unwrap_or(Sign::NoSign);
            match sign_product(sign, divisor) {
                Sign::NoSign => Err(division_by_zero()),
                sign => Ok(infinity(sign)),
            }
        }
        Specials::Infinite(None, None) => Ok(Numeric::NaN),
        Specials::Finite(a, s, b, t) => {
            if b.sign() == Sign::NoSign {
                return Err(division_by_zero());
            }
            let scale: u32 = division_scale((&a, s), (&b, t));
            Ok(number(
                scaled_quotient((&a, s), (&b, t), scale, true),
                scale,
            ))
        }
    }
}

/// `left` divided by `right`, both at their scales, at `scale` places: rounded half away from zero when `round`, otherwise truncated toward zero.
fn scaled_quotient(left: (&BigInt, u32), right: (&BigInt, u32), scale: u32, round: bool) -> BigInt {
    let ((left, s), (right, t)) = (left, right);
    let shift: i64 = i64::from(scale) - i64::from(s) + i64::from(t);
    let ten: BigInt = BigInt::from(10);
    let (numerator, denominator): (BigInt, BigInt) = match u32::try_from(shift) {
        Ok(shift) => (left * ten.pow(shift), right.clone()),
        Err(_) => (
            left.clone(),
            right * ten.pow(u32::try_from(-shift).unwrap_or(0)),
        ),
    };
    let truncated: BigInt = &numerator / &denominator;
    let remainder: BigInt = &numerator % &denominator;
    let away: bool = round && remainder.magnitude() * 2u32 >= *denominator.magnitude();
    match (away, numerator.sign() == denominator.sign()) {
        (false, _) => truncated,
        (true, true) => truncated + 1,
        (true, false) => truncated - 1,
    }
}

/// `div(left, right)`: the quotient truncated toward zero, with no places; a divisor of zero is refused with 22012.
pub(crate) fn numeric_integer_divide(
    left: &Numeric,
    right: &Numeric,
) -> Result<Numeric, EngineError> {
    match specials(left, right) {
        Specials::Finite(a, s, b, t) => match b.sign() {
            Sign::NoSign => Err(division_by_zero()),
            _ => Ok(number(scaled_quotient((&a, s), (&b, t), 0, false), 0)),
        },
        _ => numeric_divide(left, right).map(|quotient| numeric_truncate(&quotient, 0)),
    }
}

/// `left % right` and `mod(left, right)`: the remainder of the truncated quotient, with the dividend's sign, at the greater of their scales; a divisor of zero is refused with 22012.
pub(crate) fn numeric_remainder(left: &Numeric, right: &Numeric) -> Result<Numeric, EngineError> {
    match specials(left, right) {
        Specials::NaN => Ok(Numeric::NaN),
        Specials::Infinite(None, Some(_)) => Ok(left.clone()),
        Specials::Infinite(Some(_), None)
            if finite(right).is_ok_and(|(d, _)| d.sign() == Sign::NoSign) =>
        {
            Err(division_by_zero())
        }
        Specials::Infinite(..) => Ok(Numeric::NaN),
        Specials::Finite(a, s, b, t) => {
            if b.sign() == Sign::NoSign {
                return Err(division_by_zero());
            }
            let scale: u32 = s.max(t);
            Ok(number(widened(&a, s, scale) % widened(&b, t, scale), scale))
        }
    }
}

/// `abs(value)`, at its scale.
pub(crate) fn numeric_abs(value: &Numeric) -> Numeric {
    match value {
        Numeric::Finite { digits, scale } => {
            number(BigInt::from(digits.magnitude().clone()), *scale)
        }
        Numeric::NegativeInfinity => Numeric::PositiveInfinity,
        other => other.clone(),
    }
}

/// `sign(value)`: -1, 0 or 1 with no places, or NaN.
pub(crate) fn numeric_sign(value: &Numeric) -> Numeric {
    let sign: i32 = match value {
        Numeric::Finite { digits, .. } => match digits.sign() {
            Sign::Minus => -1,
            Sign::NoSign => 0,
            Sign::Plus => 1,
        },
        Numeric::PositiveInfinity => 1,
        Numeric::NegativeInfinity => -1,
        Numeric::NaN => return Numeric::NaN,
    };
    number(BigInt::from(sign), 0)
}

/// `round(value, places)`: rounded half away from zero to `places`, which may be negative, written with `places` places, or none when negative; NaN and the infinities as they are.
pub(crate) fn numeric_round(value: &Numeric, places: i64) -> Numeric {
    match value {
        Numeric::Finite { digits, scale } => {
            let places: i64 = places.clamp(ROUND_PLACES_MIN, i64::from(NUMERIC_MAX_DISPLAY_SCALE));
            let kept: u32 = u32::try_from(places.max(0)).unwrap_or(0);
            number(rounded(digits, *scale, places), kept)
        }
        other => other.clone(),
    }
}

/// `trunc(value, places)`: truncated toward zero to `places`, which may be negative, written with `places` places, or none when negative.
pub(crate) fn numeric_truncate(value: &Numeric, places: i64) -> Numeric {
    match value {
        Numeric::Finite { digits, scale } => {
            let places: i64 = places.clamp(ROUND_PLACES_MIN, i64::from(NUMERIC_MAX_DISPLAY_SCALE));
            let kept: u32 = u32::try_from(places.max(0)).unwrap_or(0);
            number(truncated(digits, *scale, places), kept)
        }
        other => other.clone(),
    }
}

/// `ceil(value)` when `up`, else `floor(value)`, with no places.
pub(crate) fn numeric_ceil_floor(value: &Numeric, up: bool) -> Numeric {
    match value {
        Numeric::Finite { digits, scale } => {
            let whole: BigInt = truncated(digits, *scale, 0);
            let exact: bool = widened(&whole, 0, *scale) == *digits;
            let step: i32 = match (exact, up, digits.sign()) {
                (false, true, Sign::Plus) => 1,
                (false, false, Sign::Minus) => -1,
                _ => 0,
            };
            number(whole + step, 0)
        }
        other => other.clone(),
    }
}

/// `gcd(left, right)` when `least`, else `lcm(left, right)`, at the greater of their scales; NaN when either is NaN or infinite.
pub(crate) fn numeric_gcd_lcm(left: &Numeric, right: &Numeric, least: bool) -> Numeric {
    let Specials::Finite(a, s, b, t) = specials(left, right) else {
        return Numeric::NaN;
    };
    let scale: u32 = s.max(t);
    let (a, b): (BigInt, BigInt) = (
        widened(&a, s, scale).magnitude().clone().into(),
        widened(&b, t, scale).magnitude().clone().into(),
    );
    let divisor: BigInt = gcd(a.clone(), b.clone());
    let digits: BigInt = match (least, divisor.sign()) {
        (true, _) => divisor,
        (false, Sign::NoSign) => BigInt::ZERO,
        (false, _) => &a / &divisor * &b,
    };
    number(digits, scale)
}

/// The greatest common divisor of two non-negative integers.
fn gcd(mut a: BigInt, mut b: BigInt) -> BigInt {
    while b.sign() != Sign::NoSign {
        let r: BigInt = &a % &b;
        a = b;
        b = r;
    }
    a
}

/// How `left` orders against `right`, as PostgreSQL orders `numeric`s: by value, whatever their scales, with -Infinity first and NaN last, equal to itself.
pub(crate) fn numeric_compare(left: &Numeric, right: &Numeric) -> Ordering {
    let rank = |value: &Numeric| match value {
        Numeric::NegativeInfinity => 0,
        Numeric::Finite { .. } => 1,
        Numeric::PositiveInfinity => 2,
        Numeric::NaN => 3,
    };
    match (left, right) {
        (
            Numeric::Finite {
                digits: a,
                scale: s,
            },
            Numeric::Finite {
                digits: b,
                scale: t,
            },
        ) => {
            let scale: u32 = (*s).max(*t);
            widened(a, *s, scale).cmp(&widened(b, *t, scale))
        }
        _ => rank(left).cmp(&rank(right)),
    }
}

/// `digits` at `scale` places rounded half away from zero to `places` places, which may be negative, read at `places.max(0)` places.
fn rounded(digits: &BigInt, scale: u32, places: i64) -> BigInt {
    let dropped: i64 = i64::from(scale) - places;
    let Ok(dropped) = u32::try_from(dropped) else {
        return widened(digits, scale, u32::try_from(places).unwrap_or(scale));
    };
    let unit: BigInt = BigInt::from(10).pow(dropped);
    let truncated: BigInt = digits / &unit;
    let remainder: BigInt = digits % &unit;
    let away: bool = remainder.magnitude() * 2u32 >= *unit.magnitude();
    let whole: BigInt = match (away, digits.sign()) {
        (true, Sign::Minus) => truncated - 1,
        (true, _) => truncated + 1,
        (false, _) => truncated,
    };
    at_scale_from(whole, places)
}

/// `digits` at `scale` places truncated toward zero to `places` places, which may be negative, read at `places.max(0)` places.
fn truncated(digits: &BigInt, scale: u32, places: i64) -> BigInt {
    let dropped: i64 = i64::from(scale) - places;
    let Ok(dropped) = u32::try_from(dropped) else {
        return widened(digits, scale, u32::try_from(places).unwrap_or(scale));
    };
    at_scale_from(digits / BigInt::from(10).pow(dropped), places)
}

/// A whole number of 10^-`places` units read at `places.max(0)` places: multiplied by 10^-`places` when `places` is negative.
fn at_scale_from(units: BigInt, places: i64) -> BigInt {
    match u32::try_from(-places) {
        Ok(power) if places < 0 => units * BigInt::from(10).pow(power),
        _ => units,
    }
}

/// The base-10000 weight and leading digit of `digits` at `scale` places, as PostgreSQL's `select_div_scale` reads them: 0 and 0 for zero.
fn leading_group(digits: &BigInt, scale: u32) -> (i64, i64) {
    if digits.sign() == Sign::NoSign {
        return (0, 0);
    }
    let text: String = digits.magnitude().to_string();
    let length: i64 = i64::try_from(text.len()).unwrap_or(i64::MAX);
    let exponent: i64 = length - 1 - i64::from(scale);
    let weight: i64 = exponent.div_euclid(DEC_DIGITS);
    let kept: i64 = length - (i64::from(scale) + weight * DEC_DIGITS);
    let first: i64 = match usize::try_from(kept) {
        Ok(kept) if kept <= text.len() => text[..kept].parse::<i64>().unwrap_or(0),
        Ok(kept) => format!("{text:0<kept$}").parse::<i64>().unwrap_or(0),
        Err(_) => 0,
    };
    (weight, first)
}

/// PostgreSQL's division by zero.
fn division_by_zero() -> EngineError {
    EngineError::new(DIVISION_BY_ZERO, "division by zero")
}

/// `value` when a `numeric` holds it, refused with 22003 when it has more integer digits than PostgreSQL's largest base-10000 weight leaves, as its `make_result` refuses it. A number of `bits` bits has at least ⌊(bits − 1)·log10 2⌋ + 1 decimal digits, so only one near the limit is compared exactly.
pub(crate) fn numeric_held(value: Numeric) -> Result<Numeric, EngineError> {
    let Numeric::Finite { digits, scale } = &value else {
        return Ok(value);
    };
    let limit: u64 = NUMERIC_MAX_INTEGER_DIGITS + u64::from(*scale);
    let near: bool = digits.bits().saturating_sub(1) * 30_103 / 100_000 + 1 >= limit;
    let over: bool = near
        && *digits.magnitude()
            >= *BigInt::from(10)
                .pow(u32::try_from(limit).unwrap_or(u32::MAX))
                .magnitude();
    match over {
        true => Err(EngineError::new(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "value overflows numeric format",
        )),
        false => Ok(value),
    }
}

/// The square root of `value`, a finite `numeric` of at least zero, at its own scale, rounded half away from zero as PostgreSQL's `sqrt_var` rounds the root it computes to one more digit.
pub(crate) fn numeric_square_root(value: &Numeric) -> Numeric {
    let Numeric::Finite { digits, scale } = value else {
        return value.clone();
    };
    let widened: BigInt = digits * BigInt::from(10).pow(*scale + 2);
    let root: BigInt = widened.sqrt();
    number((root + 5u32) / 10u32, *scale)
}
