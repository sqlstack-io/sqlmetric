//! `cbrt(double precision)` as PostgreSQL 17 answers it through glibc's `cbrt`, whose result is not always the correctly rounded cube root: glibc's `sysdeps/ieee754/dbl-64/s_cbrt.c`, step for step.

use crate::constants::FLOAT_ZERO;

/// 2^(1/3) and 2^(2/3), and the factors glibc scales the reduced root by for an exponent's remainder modulo 3, from -2 to 2.
const CBRT2: f64 = 1.259_921_049_894_873_164_8;
const SQR_CBRT2: f64 = 1.587_401_051_968_199_474_8;
const FACTORS: [f64; 5] = [1.0 / SQR_CBRT2, 1.0 / CBRT2, 1.0, CBRT2, SQR_CBRT2];

/// The coefficients of glibc's first approximation of the cube root of a mantissa from 0.5 to 1, constant term first.
const APPROXIMATION: [f64; 7] = [
    0.354_895_765_043_919_860,
    1.508_191_937_815_848_96,
    -2.114_994_941_673_712_87,
    2.446_931_225_635_344_30,
    -1.834_692_774_836_130_86,
    0.784_932_344_976_639_262,
    -0.145_263_899_385_486_377,
];

/// The bits of an `f64`'s exponent field, its bias, and the bits below it.
const EXPONENT_MASK: u64 = 0x7ff;
const EXPONENT_BIAS: i32 = 1022;
const MANTISSA_BITS: u32 = 52;

/// The power of two a subnormal number is scaled by before `frexp` reads its exponent.
const SUBNORMAL_SCALE: i32 = 54;

/// C's `frexp` of a finite, non-zero `value`: a mantissa from 0.5 to 1 with `value`'s sign, and the power of two it is scaled by.
fn frexp(value: f64) -> (f64, i32) {
    let field: u64 = (value.to_bits() >> MANTISSA_BITS) & EXPONENT_MASK;
    if field == 0 {
        let (mantissa, exponent) = frexp(value * 2f64.powi(SUBNORMAL_SCALE));
        return (mantissa, exponent - SUBNORMAL_SCALE);
    }
    let exponent: i32 = i32::try_from(field).unwrap_or_default() - EXPONENT_BIAS;
    let bits: u64 = (value.to_bits() & !(EXPONENT_MASK << MANTISSA_BITS))
        | (u64::from(EXPONENT_BIAS.unsigned_abs()) << MANTISSA_BITS);
    (f64::from_bits(bits), exponent)
}

/// The cube root of `x` as glibc's `__cbrt` computes it; zero, infinite and NaN inputs answer `x + x`.
pub(crate) fn cube_root(x: f64) -> f64 {
    if x == FLOAT_ZERO || !x.is_finite() {
        return x + x;
    }
    let (xm, xe) = frexp(x.abs());
    let [c0, c1, c2, c3, c4, c5, c6] = APPROXIMATION;
    let u: f64 = c0 + (c1 + (c2 + (c3 + (c4 + (c5 + c6 * xm) * xm) * xm) * xm) * xm) * xm;
    let t2: f64 = u * u * u;
    let index: usize = usize::try_from(2 + xe % 3).unwrap_or_default();
    let ym: f64 = u * (t2 + 2.0 * xm) / (2.0 * t2 + xm) * FACTORS[index];
    let signed: f64 = match x > FLOAT_ZERO {
        true => ym,
        false => -ym,
    };
    signed * 2f64.powi(xe / 3)
}
