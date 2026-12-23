//! PostgreSQL 17's SQLSTATEs and limits the engine answers with.

/// A number too large or small for its type.
pub(crate) const NUMERIC_VALUE_OUT_OF_RANGE: &str = "22003";
/// A division or remainder by zero.
pub(crate) const DIVISION_BY_ZERO: &str = "22012";
/// Text a type's input function does not read.
pub(crate) const INVALID_TEXT_REPRESENTATION: &str = "22P02";
/// A logarithm of zero or a negative number.
pub(crate) const INVALID_ARGUMENT_FOR_LOG: &str = "2201E";
/// A power PostgreSQL does not define, such as a negative number to a fractional power.
pub(crate) const INVALID_ARGUMENT_FOR_POWER: &str = "2201F";
/// An argument outside what a function takes, such as a negative factorial.
pub(crate) const INVALID_PARAMETER_VALUE: &str = "22023";
/// What PostgreSQL itself refuses, such as converting NaN to an integer.
pub(crate) const FEATURE_NOT_SUPPORTED: &str = "0A000";

/// The fewest significant digits a `numeric` division or root answers with.
pub(crate) const NUMERIC_MIN_SIG_DIGITS: i64 = 16;
/// The most places a `numeric` is written with.
pub(crate) const NUMERIC_MAX_DISPLAY_SCALE: u32 = 16_383;
/// The decimal digits in each base-10000 digit PostgreSQL holds a `numeric` in.
pub(crate) const DEC_DIGITS: i64 = 4;
/// The most significant digits a `numeric(p, s)` type modifier allows.
pub(crate) const NUMERIC_MAX_PRECISION: i32 = 1_000;
/// The added offset in a `numeric(p, s)` type modifier, `((p << 16) | s) + 4`.
pub(crate) const VARHDRSZ: i32 = 4;
/// The significant digits `float8` is written with when cast to `numeric`, as `DBL_DIG`.
pub(crate) const FLOAT8_DIGITS: usize = 15;
/// The significant digits `float4` is written with when cast to `numeric`, as `FLT_DIG`.
pub(crate) const FLOAT4_DIGITS: usize = 6;
/// Branches of `CASE` and its kin whose types cannot be matched.
pub(crate) const DATATYPE_MISMATCH: &str = "42804";
/// An error PostgreSQL reports as a fault of its own, not of the statement.
pub(crate) const INTERNAL_ERROR: &str = "XX000";
/// The operands of a binary operator.
pub(crate) const BINARY_OPERANDS: usize = 2;
/// The function `GREATEST` names; `LEAST` is the other extreme.
pub(crate) const GREATEST: &str = "greatest";
/// The text of a `boolean` true and false of one digit, which PostgreSQL's input function reads besides its words.
pub(crate) const TRUE_DIGIT: &str = "1";
pub(crate) const FALSE_DIGIT: &str = "0";
/// A float's zero and one, against which PostgreSQL's float functions test their arguments and answers.
pub(crate) const FLOAT_ZERO: f64 = 0.0;
pub(crate) const FLOAT_ONE: f64 = 1.0;
/// The most integer digits a `numeric` holds: PostgreSQL's largest base-10000 weight, 32767, gives 32768 groups of 4.
pub(crate) const NUMERIC_MAX_INTEGER_DIGITS: u64 = 131_072;
/// The fewest places `round` and `trunc` take, as PostgreSQL clamps them: one digit beyond the largest weight.
pub(crate) const ROUND_PLACES_MIN: i64 = -131_073;
/// The decimal digits in each base-10000 digit of PostgreSQL's binary `numeric`.
pub(crate) const NUMERIC_GROUP_DIGITS: usize = 4;
/// The bytes of a binary `numeric`'s header: its digit count, weight, sign and display scale.
pub(crate) const NUMERIC_HEADER_BYTES: usize = 8;
/// The sign words of a binary `numeric`.
pub(crate) const NUMERIC_POSITIVE: u16 = 0x0000;
pub(crate) const NUMERIC_NEGATIVE: u16 = 0x4000;
/// The sign words PostgreSQL's binary `numeric` gives NaN and the infinities, which have no digits, by the text it writes them as.
pub(crate) const NUMERIC_SPECIAL_SIGNS: [(&[u8], u16); 3] = [
    (b"NaN", 0xC000),
    (b"Infinity", 0xD000),
    (b"-Infinity", 0xF000),
];
/// The `extra_float_digits` from which PostgreSQL writes a float in its shortest exact form; below it, it rounds it.
pub(crate) const SHORTEST_FLOAT_DIGITS: i8 = 1;
/// The fewest significant digits PostgreSQL rounds a float to.
pub(crate) const LEAST_FLOAT_DIGITS: i32 = 1;
/// The decimal exponent below which PostgreSQL writes a float with an exponent.
pub(crate) const EXPONENT_BELOW: i32 = -4;
/// C's `DBL_DIG` and `FLT_DIG`: the significant digits PostgreSQL rounds a float8 and a float4 to with an `extra_float_digits` of 0, and the decimal exponents from which it writes their shortest forms with an exponent.
pub(crate) const DOUBLE_DIGITS: i32 = 15;
pub(crate) const SINGLE_DIGITS: i32 = 6;
