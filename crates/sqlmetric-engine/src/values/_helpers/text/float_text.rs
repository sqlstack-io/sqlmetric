//! A float written as PostgreSQL 17's `float8out` and `float4out` write it for the session's `extra_float_digits`.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::constants::{
    DOUBLE_DIGITS, EXPONENT_BELOW, FLOAT_ZERO, LEAST_FLOAT_DIGITS, SHORTEST_FLOAT_DIGITS,
    SINGLE_DIGITS,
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
    let (digits, exponent): (String, i32) = ryu_digits(value, single);
    shortest(&digits, exponent, value.is_sign_negative(), float_digits)
}

/// An exact decimal: `digits` times ten to the power `exponent`.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Decimal {
    digits: BigInt,
    exponent: i32,
}

impl Decimal {
    /// `value`'s magnitude, exactly: every finite float is a finite decimal.
    fn of(value: f64) -> Self {
        let bits: u64 = value.abs().to_bits();
        let (biased, fraction): (u64, u64) = (bits >> 52, bits & ((1 << 52) - 1));
        let (mantissa, power): (u64, i32) = match biased {
            0 => (fraction, -1074),
            _ => (fraction | (1 << 52), biased as i32 - 1075),
        };
        match power >= 0 {
            true => Self {
                digits: BigInt::from(mantissa) << power,
                exponent: 0,
            },
            false => Self {
                digits: BigInt::from(mantissa) * BigInt::from(5).pow(power.unsigned_abs()),
                exponent: power,
            },
        }
    }

    /// `self`'s digits scaled to the power `exponent`, which is at most its own.
    fn scaled(&self, exponent: i32) -> BigInt {
        &self.digits * BigInt::from(10).pow((self.exponent - exponent).unsigned_abs())
    }

    /// Halfway between `self` and `other`.
    fn halfway(&self, other: &Self) -> Self {
        let exponent: i32 = self.exponent.min(other.exponent);
        let sum: BigInt = self.scaled(exponent) + other.scaled(exponent);
        match (&sum % 2u8) == BigInt::from(0) {
            true => Self {
                digits: sum / 2u8,
                exponent,
            },
            false => Self {
                digits: sum * 5u8,
                exponent: exponent - 1,
            },
        }
    }

    /// `self` reflected about `centre`: as far past it as `self` is short of it, as the halfway point past the largest float lies.
    fn reflected(&self, centre: &Self) -> Self {
        let exponent: i32 = self.exponent.min(centre.exponent);
        Self {
            digits: centre.scaled(exponent) * 2u8 - self.scaled(exponent),
            exponent,
        }
    }

    /// How `self` compares with `other`.
    fn compared(&self, other: &Self) -> Ordering {
        let exponent: i32 = self.exponent.min(other.exponent);
        self.scaled(exponent).cmp(&other.scaled(exponent))
    }

    /// How far `self` is from `other`.
    fn distance(&self, other: &Self) -> BigInt {
        let exponent: i32 = self.exponent.min(other.exponent);
        let difference: BigInt = self.scaled(exponent) - other.scaled(exponent);
        match difference.sign() {
            num_bigint::Sign::Minus => -difference,
            _ => difference,
        }
    }
}

/// `value`'s shortest significant digits, a float4's when `single`, and the decimal exponent of the first, as PostgreSQL 17's Ryu writes them: the digits nearest `value` strictly between the halfway points to its neighbouring floats, the even last digit on a tie, at the fewest digits that have one. Rust's shortest form has as few digits or fewer, but takes a halfway point itself, which Ryu's open interval leaves out, as PostgreSQL builds it without `STRICTLY_SHORTEST`, and rounds a tie up.
fn ryu_digits(value: f64, single: bool) -> (String, i32) {
    let (written, below, above): (String, f64, f64) = match single {
        true => {
            let narrow: f32 = (value as f32).abs();
            (
                format!("{narrow:e}"),
                f64::from(narrow.next_down()),
                f64::from(narrow.next_up()),
            )
        }
        false => (
            format!("{:e}", value.abs()),
            value.abs().next_down(),
            value.abs().next_up(),
        ),
    };
    let (mantissa, exponent) = written.split_once('e').unwrap_or((&written, "0"));
    let exponent: i32 = exponent.parse().unwrap_or(0);
    let digits: String = mantissa.replace('.', "");
    if value == FLOAT_ZERO {
        return (digits, exponent);
    }
    let exact: Decimal = Decimal::of(match single {
        true => f64::from((value as f32).abs()),
        false => value.abs(),
    });
    let low: Decimal = exact.halfway(&Decimal::of(below));
    let high: Decimal = match above.is_finite() {
        true => exact.halfway(&Decimal::of(above)),
        false => low.reflected(&exact),
    };
    let inside = |candidate: &Decimal| {
        candidate.compared(&low) == Ordering::Greater && candidate.compared(&high) == Ordering::Less
    };
    nearest_inside(&exact, digits.len(), &inside).unwrap_or((digits, exponent))
}

/// The digits nearest `exact` that `inside` accepts, at the fewest significant digits from `fewest` that have any, and the decimal exponent of the first; the even last digit on a tie.
fn nearest_inside(
    exact: &Decimal,
    fewest: usize,
    inside: &dyn Fn(&Decimal) -> bool,
) -> Option<(String, i32)> {
    let length: usize = exact.digits.to_string().len();
    for count in fewest..=length {
        let dropped: u32 = (length - count) as u32;
        let floor: BigInt = &exact.digits / BigInt::from(10).pow(dropped);
        let exponent: i32 = exact.exponent + dropped as i32;
        let mut candidates: Vec<Decimal> = vec![Decimal {
            digits: floor.clone(),
            exponent,
        }];
        if floor.clone() * BigInt::from(10).pow(dropped) != exact.digits {
            candidates.push(Decimal {
                digits: floor + 1u8,
                exponent,
            });
        }
        candidates.retain(|candidate| inside(candidate));
        candidates.sort_by(|left, right| {
            left.distance(exact)
                .cmp(&right.distance(exact))
                .then_with(|| (&left.digits % 2u8).cmp(&(&right.digits % 2u8)))
        });
        if let Some(nearest) = candidates.into_iter().next() {
            let text: String = nearest.digits.to_string();
            let trimmed: &str = text.trim_end_matches('0');
            let first: i32 = nearest.exponent + text.len() as i32 - 1;
            return Some((trimmed.to_owned(), first));
        }
    }
    None
}

/// A float's shortest significant `digits`, the first at the decimal `exponent`, negative when `negative`, written fixed, unless its exponent is below -4 or from `exponent_from`, when it takes an exponent with a sign and at least two digits, as in `1e+20` and `1e-07`.
fn shortest(digits: &str, exponent: i32, negative: bool, exponent_from: i32) -> String {
    let sign: &str = match negative {
        true => "-",
        false => "",
    };
    if exponent >= EXPONENT_BELOW && exponent < exponent_from {
        let fixed: String = match usize::try_from(exponent) {
            Err(_) => format!(
                "0.{}{digits}",
                "0".repeat(exponent.unsigned_abs() as usize - 1)
            ),
            Ok(whole) if whole + 1 >= digits.len() => {
                format!("{digits}{}", "0".repeat(whole + 1 - digits.len()))
            }
            Ok(whole) => format!("{}.{}", &digits[..=whole], &digits[whole + 1..]),
        };
        return format!("{sign}{fixed}");
    }
    let mantissa: String = match digits.split_at(1) {
        (first, "") => first.to_owned(),
        (first, rest) => format!("{first}.{rest}"),
    };
    let exponent_sign: char = match exponent.is_negative() {
        true => '-',
        false => '+',
    };
    format!(
        "{sign}{mantissa}e{exponent_sign}{:02}",
        exponent.unsigned_abs()
    )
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
