//! `numeric(x)`, a cast to an unconstrained `numeric`, as `CAST(x AS numeric)` is rewritten: it keeps every digit of what it casts, as PostgreSQL's does, or is refused. A decimal keeps its scale and an integer gets none. Text is read as PostgreSQL reads it, and a float as the 15 significant digits of a `double precision`, or the 6 of a `real`, that PostgreSQL keeps. A literal, which the client's cast is rewritten as `NUMERIC_LITERAL` of, gets the places its value needs. A column of text or floats gets `NUMERIC_SCALE` places, and `NumericInputScale` gives the display scale PostgreSQL reads each row with, which `NumericScales` carries; a row whose value needs more places is refused rather than rounded.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, Decimal128Array, Decimal256Array, Int32Array,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{
    DECIMAL128_MAX_PRECISION, DataType, Field, FieldRef, Float32Type, Float64Type,
};
use datafusion::common::{Result, ScalarValue};
use datafusion::logical_expr::{
    ColumnarValue, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDFImpl, Signature,
};
use num_bigint::{BigInt, Sign};

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused, wide};
use crate::dev::constants::{
    DECIMAL_RADIX, DOUBLE_NUMERIC_DIGITS, FEATURE_NOT_SUPPORTED, INVALID_TEXT_REPRESENTATION,
    MAX_DISPLAY_SCALE, NUMERIC_CAST, NUMERIC_INPUT_SCALE, NUMERIC_LITERAL, NUMERIC_PRECISION,
    NUMERIC_SCALE, NUMERIC_SPECIAL_VALUES, NUMERIC_VALUE_OUT_OF_RANGE, RADIX_PREFIXES,
    SINGLE_NUMERIC_DIGITS,
};
use crate::dev::models::Number;

/// `numeric(x)`; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericCast {
    pub(crate) signature: Signature,
    /// Whether this is `NUMERIC_LITERAL`, whose argument the client wrote as a literal, so its type is the places the literal's value needs; `numeric` is typed by its argument's type alone, which stays the same when DataFusion folds the argument into a literal.
    pub(crate) literal: bool,
}

impl ScalarUDFImpl for NumericCast {
    fn name(&self) -> &str {
        match self.literal {
            true => NUMERIC_LITERAL,
            false => NUMERIC_CAST,
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        match arg_types {
            [argument] => cast_type(argument, None),
            _ => Err(refused(
                FEATURE_NOT_SUPPORTED,
                "numeric takes one value".to_string(),
            )),
        }
    }

    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        let literal: Option<&ScalarValue> = match self.literal {
            true => args.scalar_arguments.first().copied().flatten(),
            false => None,
        };
        let data_type: DataType = cast_type(args.arg_fields[0].data_type(), literal)?;
        Ok(Arc::new(Field::new(self.name(), data_type, true)))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let (precision, scale): (u8, i8) = match args.return_field.data_type() {
            DataType::Decimal128(precision, scale) | DataType::Decimal256(precision, scale) => {
                (*precision, *scale)
            }
            other => {
                return Err(refused(
                    FEATURE_NOT_SUPPORTED,
                    format!("numeric cannot answer {other}"),
                ));
            }
        };
        let read: DataType = args.args[0].data_type();
        if !(text(&read) || float(&read)) {
            return args.args[0].cast_to(args.return_field.data_type(), None);
        }
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let placing: Placing = Placing {
            scale: u32::from(scale.unsigned_abs()),
            precision,
        };
        let mut digits: Vec<Option<BigInt>> = Vec::with_capacity(arrays[0].len());
        for value in values(&arrays[0])? {
            digits.push(match value {
                Some(value) => Some(placing.placed(&value)?),
                None => None,
            });
        }
        let answers: ArrayRef = match args.return_field.data_type() {
            DataType::Decimal128(..) => Arc::new(
                digits
                    .iter()
                    .map(|digits: &Option<BigInt>| digits.as_ref().map(narrow).transpose())
                    .collect::<Result<Decimal128Array>>()?
                    .with_precision_and_scale(precision, scale)?,
            ),
            _ => Arc::new(
                digits
                    .iter()
                    .map(|digits: &Option<BigInt>| digits.as_ref().map(wide).transpose())
                    .collect::<Result<Decimal256Array>>()?
                    .with_precision_and_scale(precision, scale)?,
            ),
        };
        answered(answers, scalar)
    }
}

/// `sqlmetric_numeric_input_scale(x)`, the display scale PostgreSQL reads each row of a text or float column cast to `numeric` with: the places text is written with, less its exponent, as `1.50` has 2, and those of the 15 significant digits of a `double precision`, or 6 of a `real`, without trailing zeros, as `1.5` has 1.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericInputScale {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericInputScale {
    fn name(&self) -> &str {
        NUMERIC_INPUT_SCALE
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Int32)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let mut scales: Vec<Option<i32>> = Vec::with_capacity(arrays[0].len());
        for value in values(&arrays[0])? {
            scales.push(value.map(|value: Number| places(&value)));
        }
        answered(Arc::new(Int32Array::from(scales)), scalar)
    }
}

/// The display scale PostgreSQL reads `literal`, text or a float, with as a `numeric`; none for another literal or NULL.
pub(crate) fn literal_scale(literal: &ScalarValue) -> Result<Option<i32>> {
    Ok(literal_number(literal)?.map(|value: Number| places(&value)))
}

/// The places `value` is written with.
fn places(value: &Number) -> i32 {
    i32::try_from(value.scale).unwrap_or(MAX_DISPLAY_SCALE)
}

/// How each value of a column is held: at `scale` places, in at most `precision` digits.
struct Placing {
    scale: u32,
    precision: u8,
}

impl Placing {
    /// `value`'s digits at `scale` places; refused with 0A000 when it needs more places, and with 22003 beyond `precision` digits.
    fn placed(&self, value: &Number) -> Result<BigInt> {
        let value: Number = trimmed(value);
        if value.scale > self.scale {
            return Err(refused(
                FEATURE_NOT_SUPPORTED,
                format!(
                    "dev casts a column of text or floats to numeric with {} decimal places; PostgreSQL's value needs {}",
                    self.scale, value.scale
                ),
            ));
        }
        let digits: BigInt = value.digits * BigInt::from(10).pow(self.scale - value.scale);
        if *digits.magnitude() >= *BigInt::from(10).pow(u32::from(self.precision)).magnitude() {
            return Err(refused(
                NUMERIC_VALUE_OUT_OF_RANGE,
                "numeric value out of range".to_string(),
            ));
        }
        Ok(digits)
    }
}

/// The type `numeric(x)` answers for an argument of `argument`, the literal `literal` when it is one: a decimal's own scale, none for an integer, the places a text or float literal's value needs, none for NULL or a parameter whose type is not yet known, and `NUMERIC_SCALE` for a column of text or floats. A parameter bound as text is typed `NUMERIC_SCALE` once bound, which `bound_refusal` refuses where that changes the answer. A literal needing more than `NUMERIC_PRECISION` digits is refused.
fn cast_type(argument: &DataType, literal: Option<&ScalarValue>) -> Result<DataType> {
    let value: Option<Number> = match literal {
        Some(literal) if !literal.is_null() && (text(argument) || float(argument)) => {
            literal_number(literal)?
        }
        _ => None,
    };
    if let Some(value) = value {
        let value: Number = match float(argument) {
            true => trimmed(&value),
            false => value,
        };
        return value_type(&value);
    }
    Ok(match argument {
        DataType::Decimal128(_, scale) => DataType::Decimal128(DECIMAL128_MAX_PRECISION, *scale),
        DataType::Decimal256(_, scale) => DataType::Decimal256(NUMERIC_PRECISION, *scale),
        integer if integer.is_integer() || *integer == DataType::Null => {
            DataType::Decimal128(DECIMAL128_MAX_PRECISION, 0)
        }
        _ => DataType::Decimal256(NUMERIC_PRECISION, NUMERIC_SCALE),
    })
}

/// The decimal type that holds `value` with its places: a `Decimal128` when 38 digits do, else a `Decimal256`; refused beyond 76.
fn value_type(value: &Number) -> Result<DataType> {
    let length: u32 = u32::try_from(value.digits.magnitude().to_string().len()).unwrap_or(u32::MAX);
    let digits: u32 = length.max(value.scale + 1);
    let scale: i8 = match i8::try_from(value.scale) {
        Ok(scale) if digits <= u32::from(NUMERIC_PRECISION) => scale,
        _ => {
            return Err(refused(
                FEATURE_NOT_SUPPORTED,
                format!(
                    "dev holds a numeric to {NUMERIC_PRECISION} digits; this value needs {digits}"
                ),
            ));
        }
    };
    Ok(match digits <= u32::from(DECIMAL128_MAX_PRECISION) {
        true => DataType::Decimal128(DECIMAL128_MAX_PRECISION, scale),
        false => DataType::Decimal256(NUMERIC_PRECISION, scale),
    })
}

/// The number a text or float literal holds; none for another literal.
fn literal_number(literal: &ScalarValue) -> Result<Option<Number>> {
    Ok(match literal {
        ScalarValue::Utf8(Some(text))
        | ScalarValue::Utf8View(Some(text))
        | ScalarValue::LargeUtf8(Some(text)) => Some(parsed(text)?),
        ScalarValue::Float64(Some(value)) => Some(float_number(*value, DOUBLE_NUMERIC_DIGITS)?),
        ScalarValue::Float32(Some(value)) => {
            Some(float_number(f64::from(*value), SINGLE_NUMERIC_DIGITS)?)
        }
        _ => None,
    })
}

/// The numbers of `array`, text or floats, as PostgreSQL reads each as a `numeric`; NULL as none.
fn values(array: &ArrayRef) -> Result<Vec<Option<Number>>> {
    let mut numbers: Vec<Option<Number>> = Vec::with_capacity(array.len());
    match array.data_type() {
        DataType::Float64 => {
            for value in array.as_primitive::<Float64Type>() {
                numbers.push(
                    value
                        .map(|value: f64| float_number(value, DOUBLE_NUMERIC_DIGITS))
                        .transpose()?,
                );
            }
        }
        DataType::Float32 | DataType::Float16 => {
            let singles: ArrayRef = cast(array, &DataType::Float32)?;
            for value in singles.as_primitive::<Float32Type>() {
                numbers.push(
                    value
                        .map(|value: f32| float_number(f64::from(value), SINGLE_NUMERIC_DIGITS))
                        .transpose()?,
                );
            }
        }
        _ => {
            let texts: ArrayRef = cast(array, &DataType::Utf8)?;
            for text in texts.as_string::<i32>() {
                numbers.push(text.map(parsed).transpose()?);
            }
        }
    }
    Ok(numbers)
}

/// `text` as PostgreSQL reads it as a `numeric`: digits with an optional sign, point and exponent, around spaces, keeping the places written, or an integer written in hexadecimal, octal or binary after `0x`, `0o` or `0b`, with single underscores allowed between digits; refused with 22P02 when it is no number, and with 0A000 for `NaN` and `Infinity`, which dev's numerics do not hold.
pub(crate) fn parsed(text: &str) -> Result<Number> {
    let trimmed: &str = text.trim();
    if NUMERIC_SPECIAL_VALUES.iter().any(|special: &&str| {
        trimmed
            .strip_prefix(['+', '-'])
            .unwrap_or(trimmed)
            .eq_ignore_ascii_case(special)
    }) {
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!("dev's numerics do not hold {trimmed}"),
        ));
    }
    let invalid = || {
        refused(
            INVALID_TEXT_REPRESENTATION,
            format!("invalid input syntax for type numeric: \"{text}\""),
        )
    };
    let (negative, unsigned): (bool, &str) = match trimmed.strip_prefix('-') {
        Some(unsigned) => (true, unsigned),
        None => (false, trimmed.strip_prefix('+').unwrap_or(trimmed)),
    };
    for (prefix, radix) in RADIX_PREFIXES {
        let Some(start) = unsigned.get(..prefix.len()) else {
            continue;
        };
        if !start.eq_ignore_ascii_case(prefix) {
            continue;
        }
        let digits: String = grouped(&unsigned[prefix.len()..], radix, true).ok_or_else(invalid)?;
        let magnitude: BigInt =
            BigInt::parse_bytes(digits.as_bytes(), radix).ok_or_else(invalid)?;
        return Ok(Number {
            digits: match negative {
                true => -magnitude,
                false => magnitude,
            },
            scale: 0,
        });
    }
    let (mantissa, exponent): (&str, i64) = match unsigned.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => {
            let (sign, written): (&str, &str) = match exponent.strip_prefix(['+', '-']) {
                Some(written) => (&exponent[..1], written),
                None => ("", exponent),
            };
            let digits: String = grouped(written, DECIMAL_RADIX, false).ok_or_else(invalid)?;
            match format!("{sign}{digits}").parse::<i64>() {
                Ok(exponent) => (mantissa, exponent),
                Err(_) => return Err(invalid()),
            }
        }
        None => (unsigned, 0),
    };
    let (whole, fraction): (&str, &str) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let (Some(whole), Some(fraction)) = (
        grouped(whole, DECIMAL_RADIX, false),
        grouped(fraction, DECIMAL_RADIX, false),
    ) else {
        return Err(invalid());
    };
    let digits: String = format!("{whole}{fraction}");
    if digits.is_empty() || !digits.bytes().all(|byte: u8| byte.is_ascii_digit()) {
        return Err(invalid());
    }
    if exponent.unsigned_abs() > u64::from(MAX_DISPLAY_SCALE.unsigned_abs()) {
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!("dev holds a numeric to {NUMERIC_PRECISION} digits; \"{trimmed}\" needs more"),
        ));
    }
    let magnitude: BigInt = digits.parse::<BigInt>().map_err(|_| invalid())?;
    let signed: BigInt = match negative {
        true => -magnitude,
        false => magnitude,
    };
    let places: i64 = fraction.len() as i64 - exponent;
    Ok(match u32::try_from(places) {
        Ok(scale) => Number {
            digits: signed,
            scale,
        },
        Err(_) => Number {
            digits: signed * BigInt::from(10).pow((-places) as u32),
            scale: 0,
        },
    })
}

/// `written`, digits in `radix` that PostgreSQL lets single underscores separate, as `1_000` or, after a prefix such as `0x` when `after_prefix`, `0x_1A`, without the underscores; none when an underscore is not between two digits.
fn grouped(written: &str, radix: u32, after_prefix: bool) -> Option<String> {
    let characters: Vec<char> = written.chars().collect();
    let mut digits: String = String::with_capacity(written.len());
    for (index, character) in characters.iter().enumerate() {
        if *character != '_' {
            digits.push(*character);
            continue;
        }
        let before: bool = match index.checked_sub(1) {
            Some(previous) => characters[previous].is_digit(radix),
            None => after_prefix,
        };
        let after: bool = characters
            .get(index + 1)
            .is_some_and(|next: &char| next.is_digit(radix));
        if !(before && after) {
            return None;
        }
    }
    Some(digits)
}

/// `value`, a float, as the `numeric` PostgreSQL makes of it: its first `digits` significant digits, without trailing zeros; refused with 0A000 for NaN and the infinities.
fn float_number(value: f64, digits: usize) -> Result<Number> {
    if !value.is_finite() {
        let word: &str = match (value.is_nan(), value.is_sign_negative()) {
            (true, _) => "NaN",
            (false, true) => "-Infinity",
            (false, false) => "Infinity",
        };
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!("dev's numerics do not hold {word}"),
        ));
    }
    let written: String = format!("{value:.*e}", digits - 1);
    Ok(trimmed(&parsed(&written)?))
}

/// `text`, a float literal read as a `double precision`, or a `real` when `single`, written as the `numeric` PostgreSQL casts it to, such as `0.000000000001` for `1e-12`; none when it is no finite float.
pub(crate) fn float_text(text: &str, single: bool) -> Option<String> {
    let read: (Result<f64, std::num::ParseFloatError>, usize) = match single {
        true => (text.parse::<f32>().map(f64::from), SINGLE_NUMERIC_DIGITS),
        false => (text.parse::<f64>(), DOUBLE_NUMERIC_DIGITS),
    };
    let number: Number = match read {
        (Ok(value), digits) if value.is_finite() => match float_number(value, digits) {
            Ok(number) => number,
            Err(_) => return None,
        },
        _ => return None,
    };
    let scale: usize = number.scale as usize;
    let magnitude: String = number.digits.magnitude().to_string();
    let padded: String = match magnitude.len() <= scale {
        true => format!("{}{magnitude}", "0".repeat(scale + 1 - magnitude.len())),
        false => magnitude,
    };
    let (whole, fraction): (&str, &str) = padded.split_at(padded.len() - scale);
    let sign: &str = match number.digits.sign() {
        Sign::Minus => "-",
        _ => "",
    };
    Some(match fraction.is_empty() {
        true => format!("{sign}{whole}"),
        false => format!("{sign}{whole}.{fraction}"),
    })
}

/// `value` without the trailing zeros of its places.
fn trimmed(value: &Number) -> Number {
    let ten: BigInt = BigInt::from(10);
    let mut trimmed: Number = value.clone();
    while trimmed.scale > 0 && (&trimmed.digits % &ten) == BigInt::ZERO {
        trimmed.digits /= &ten;
        trimmed.scale -= 1;
    }
    if trimmed.digits.sign() == Sign::NoSign {
        trimmed.scale = 0;
    }
    trimmed
}

/// Whether `data_type` is text.
fn text(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Utf8 | DataType::Utf8View | DataType::LargeUtf8
    )
}

/// Whether `data_type` is a float.
fn float(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Float16 | DataType::Float32 | DataType::Float64
    )
}

/// `digits` as a 128-bit integer; refused with 22003 when it does not fit.
fn narrow(digits: &BigInt) -> Result<i128> {
    i128::try_from(digits).map_err(|_| {
        refused(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "numeric value out of range".to_string(),
        )
    })
}
