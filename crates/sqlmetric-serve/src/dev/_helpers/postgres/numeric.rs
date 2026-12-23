//! PostgreSQL's `numeric` division and `avg`: each quotient is rounded to the scale PostgreSQL's `select_div_scale` picks for its row, so its value is PostgreSQL's, and held at `NUMERIC_SCALE` places in a `Decimal256`. A row whose quotient needs more places, or more integer digits than the type leaves, is refused rather than rounded. `numeric_div_scale` and `avg_scale` give each row's scale, which `numeric_display` writes the top-level values with.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, Decimal128Array, Decimal256Array, Int32Array, Int64Array,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{
    DECIMAL_DEFAULT_SCALE, DECIMAL128_MAX_PRECISION, DataType, Decimal128Type, Decimal256Type,
    Field, FieldRef, Int64Type, i256,
};
use datafusion::common::{DataFusionError, Result, ScalarValue};
use datafusion::functions::math::{round, trunc};
use datafusion::functions_aggregate::average::avg_udaf;
use datafusion::logical_expr::function::{AccumulatorArgs, StateFieldsArgs};
use datafusion::logical_expr::{
    Accumulator, AggregateUDF, AggregateUDFImpl, ColumnarValue, ReturnFieldArgs,
    ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
};
use num_bigint::{BigInt, Sign};

use crate::dev::constants::{
    DECIMAL_DIGITS_PER_GROUP, DIVISION_BY_ZERO, FEATURE_NOT_SUPPORTED, LEAST_DIVISION_DIGITS,
    MAX_DISPLAY_SCALE, NUMERIC_CAST, NUMERIC_PRECISION, NUMERIC_SCALE, NUMERIC_VALUE_OUT_OF_RANGE,
};
use crate::dev::models::{Number, PostgresError};

/// `numeric_div(numeric, numeric)`, PostgreSQL's `/` between two `numeric`s, or a `numeric` and an integer: the quotient rounded half away from zero to the row's `select_div_scale`.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericDivision {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericDivision {
    fn name(&self) -> &str {
        "numeric_div"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        division_operands(arg_types)
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(numeric_type())
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let quotients: Decimal256Array = (0..arrays[0].len())
            .map(
                |row: usize| match (number(&arrays[0], row)?, number(&arrays[1], row)?) {
                    (Some(dividend), Some(divisor)) => {
                        Ok(Some(held(&quotient(&dividend, &divisor)?)?))
                    }
                    _ => Ok(None),
                },
            )
            .collect::<Result<Decimal256Array>>()?
            .with_precision_and_scale(NUMERIC_PRECISION, NUMERIC_SCALE)?;
        answered(Arc::new(quotients), scalar)
    }
}

/// `sqlmetric_numeric_div_scale(numeric, numeric)`, the scale `numeric_div` rounds each row's quotient to, as PostgreSQL writes it.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericDivisionScale {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericDivisionScale {
    fn name(&self) -> &str {
        "sqlmetric_numeric_div_scale"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        division_operands(arg_types)
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Int32)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let scales: Int32Array = (0..arrays[0].len())
            .map(
                |row: usize| match (number(&arrays[0], row)?, number(&arrays[1], row)?) {
                    (Some(dividend), Some(divisor)) => {
                        Ok(Some(division_scale(&dividend, &divisor)))
                    }
                    _ => Ok(None),
                },
            )
            .collect::<Result<Int32Array>>()?;
        answered(Arc::new(scales), scalar)
    }
}

/// `avg`, as PostgreSQL's: of integers or `numeric`s, their sum divided by their count as `numeric_div` divides; of floats, DataFusion's.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct PostgresAvg {
    pub(crate) signature: Signature,
    /// Whether it answers each group's scale, as `avg_scale`, rather than its average.
    pub(crate) scale: bool,
}

impl AggregateUDFImpl for PostgresAvg {
    fn name(&self) -> &str {
        match self.scale {
            true => "sqlmetric_avg_scale",
            false => "avg",
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        match arg_types {
            [argument] if exact(argument) => Ok(vec![operand(argument)?]),
            [DataType::Float16 | DataType::Float32 | DataType::Float64] => {
                Ok(vec![DataType::Float64])
            }
            [other] => Ok(vec![other.clone()]),
            _ => Err(DataFusionError::Plan("avg takes one argument".to_string())),
        }
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        match (arg_types, self.scale) {
            ([argument], true) if exact(argument) => Ok(DataType::Int32),
            ([argument], false) if exact(argument) => Ok(numeric_type()),
            _ => float_average().return_type(arg_types),
        }
    }

    fn accumulator(&self, acc_args: AccumulatorArgs) -> Result<Box<dyn Accumulator>> {
        match acc_args
            .expr_fields
            .first()
            .map(|field: &FieldRef| field.data_type())
        {
            Some(argument) if exact(argument) => Ok(Box::new(ExactAverage {
                sum: BigInt::ZERO,
                count: 0,
                scale: decimal_scale(argument)?,
                answers_scale: self.scale,
            })),
            _ => float_average().inner().accumulator(acc_args),
        }
    }

    fn state_fields(&self, args: StateFieldsArgs) -> Result<Vec<FieldRef>> {
        match args
            .input_fields
            .first()
            .map(|field: &FieldRef| field.data_type())
        {
            Some(argument) if exact(argument) => Ok(vec![
                Arc::new(Field::new(
                    format!("{}[sum]", args.name),
                    DataType::Decimal256(NUMERIC_PRECISION, decimal_scale(argument)?),
                    true,
                )),
                Arc::new(Field::new(
                    format!("{}[count]", args.name),
                    DataType::Int64,
                    true,
                )),
            ]),
            _ => float_average().inner().state_fields(args),
        }
    }
}

/// The running sum, at `scale` places, and count of an `avg` of integers or `numeric`s.
#[derive(Debug)]
struct ExactAverage {
    sum: BigInt,
    count: i64,
    scale: i8,
    answers_scale: bool,
}

impl Accumulator for ExactAverage {
    fn update_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        for row in 0..values[0].len() {
            if let Some(value) = number(&values[0], row)? {
                self.sum += value.digits;
                self.count += 1;
            }
        }
        Ok(())
    }

    fn merge_batch(&mut self, states: &[ArrayRef]) -> Result<()> {
        let counts: &Int64Array = states[1].as_primitive::<Int64Type>();
        for row in 0..states[0].len() {
            if let Some(sum) = number(&states[0], row)? {
                self.sum += sum.digits;
            }
            self.count += counts.value(row);
        }
        Ok(())
    }

    fn state(&mut self) -> Result<Vec<ScalarValue>> {
        Ok(vec![
            ScalarValue::Decimal256(Some(wide(&self.sum)?), NUMERIC_PRECISION, self.scale),
            ScalarValue::Int64(Some(self.count)),
        ])
    }

    fn evaluate(&mut self) -> Result<ScalarValue> {
        let sum: Number = Number {
            digits: self.sum.clone(),
            scale: u32::from(self.scale.unsigned_abs()),
        };
        let count: Number = Number {
            digits: BigInt::from(self.count),
            scale: 0,
        };
        Ok(match (self.count, self.answers_scale) {
            (0, true) => ScalarValue::Int32(None),
            (0, false) => ScalarValue::Decimal256(None, NUMERIC_PRECISION, NUMERIC_SCALE),
            (_, true) => ScalarValue::Int32(Some(division_scale(&sum, &count))),
            (_, false) => ScalarValue::Decimal256(
                Some(held(&quotient(&sum, &count)?)?),
                NUMERIC_PRECISION,
                NUMERIC_SCALE,
            ),
        })
    }

    fn size(&self) -> usize {
        size_of_val(self) + self.sum.bits().div_ceil(8) as usize
    }
}

/// The scale PostgreSQL's `select_div_scale` gives `dividend / divisor`: at least 16 significant digits, and no fewer places than either operand's scale.
pub(crate) fn division_scale(dividend: &Number, divisor: &Number) -> i32 {
    let (dividend_weight, dividend_first) = leading_group(dividend);
    let (divisor_weight, divisor_first) = leading_group(divisor);
    let mut quotient_weight: i64 = dividend_weight - divisor_weight;
    if dividend_first <= divisor_first {
        quotient_weight -= 1;
    }
    let scale: i64 = LEAST_DIVISION_DIGITS - quotient_weight * DECIMAL_DIGITS_PER_GROUP;
    let scale: i64 = scale
        .max(i64::from(dividend.scale))
        .max(i64::from(divisor.scale))
        .max(0);
    i32::try_from(scale.min(i64::from(MAX_DISPLAY_SCALE))).unwrap_or(MAX_DISPLAY_SCALE)
}

/// `dividend / divisor` at the scale `division_scale` picks, rounded half away from zero, as PostgreSQL's `div_var` rounds; a divisor of zero is refused with PostgreSQL's error.
pub(crate) fn quotient(dividend: &Number, divisor: &Number) -> Result<Number> {
    if divisor.digits.sign() == Sign::NoSign {
        return Err(refused(DIVISION_BY_ZERO, "division by zero".to_string()));
    }
    let scale: i32 = division_scale(dividend, divisor);
    let shift: i64 = i64::from(scale) - i64::from(dividend.scale) + i64::from(divisor.scale);
    let ten: BigInt = BigInt::from(10);
    let (numerator, denominator): (BigInt, BigInt) = match u32::try_from(shift) {
        Ok(shift) => (&dividend.digits * ten.pow(shift), divisor.digits.clone()),
        Err(_) => (
            dividend.digits.clone(),
            &divisor.digits * ten.pow(u32::try_from(-shift).unwrap_or(u32::MAX)),
        ),
    };
    let truncated: BigInt = &numerator / &denominator;
    let remainder: BigInt = &numerator % &denominator;
    let rounds_away: bool = remainder.magnitude() * 2u32 >= *denominator.magnitude();
    let away: BigInt = match numerator.sign() == denominator.sign() {
        true => BigInt::from(1),
        false => BigInt::from(-1),
    };
    Ok(Number {
        digits: match rounds_away {
            true => truncated + away,
            false => truncated,
        },
        scale: u32::try_from(scale).unwrap_or(0),
    })
}

/// `value` held at `NUMERIC_SCALE` places: refused with 0A000 naming the limit when it has more places, and with PostgreSQL's 22003 when it has more integer digits than the type leaves.
pub(crate) fn held(value: &Number) -> Result<i256> {
    let places: u32 = u32::from(NUMERIC_SCALE.unsigned_abs());
    if value.scale > places {
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            format!(
                "dev holds a numeric quotient or average to {places} decimal places; PostgreSQL's answer needs {}",
                value.scale
            ),
        ));
    }
    let digits: BigInt = &value.digits * BigInt::from(10).pow(places - value.scale);
    let limit: BigInt = BigInt::from(10).pow(u32::from(NUMERIC_PRECISION));
    if *digits.magnitude() >= *limit.magnitude() {
        return Err(refused(
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!(
                "numeric value out of range: dev holds a quotient or average to {} integer digits",
                u32::from(NUMERIC_PRECISION) - places
            ),
        ));
    }
    wide(&digits)
}

/// `error`, PostgreSQL's error with SQLSTATE `code`, as DataFusion carries it.
pub(crate) fn refused(code: &'static str, message: String) -> DataFusionError {
    DataFusionError::External(Box::new(PostgresError { code, message }))
}

/// Whether `data_type` holds a division's or an `avg`'s result, or one computed from it by multiplying, adding or subtracting: a `Decimal256` of `NUMERIC_SCALE` places or more, whose display scale dev does not carry.
pub(crate) fn unscaled(data_type: &DataType) -> bool {
    matches!(data_type, DataType::Decimal256(_, scale) if *scale >= NUMERIC_SCALE)
}

/// The refusal of `operation` over a division's or an `avg`'s result, whose answer PostgreSQL scales by that result's display scale, which dev does not carry.
pub(crate) fn unknown_scale_message(operation: &str) -> String {
    format!(
        "sqlmetric dev does not carry the display scale of a numeric division or avg result, which PostgreSQL's {operation} of one depends on; this statement is refused"
    )
}

/// The `Decimal256` division and `avg` answer.
pub(crate) fn numeric_type() -> DataType {
    DataType::Decimal256(NUMERIC_PRECISION, NUMERIC_SCALE)
}

/// Whether `data_type` is one `numeric_div` and `avg` divide exactly: an integer or a decimal.
pub(crate) fn exact(data_type: &DataType) -> bool {
    data_type.is_integer()
        || matches!(
            data_type,
            DataType::Decimal128(..) | DataType::Decimal256(..)
        )
}

/// The base-10000 weight and leading digit of `value`, as PostgreSQL's `select_div_scale` reads them: 0 and 0 for zero.
fn leading_group(value: &Number) -> (i64, i64) {
    if value.digits.sign() == Sign::NoSign {
        return (0, 0);
    }
    let digits: String = value.digits.magnitude().to_string();
    let length: i64 = i64::try_from(digits.len()).unwrap_or(i64::MAX);
    let exponent: i64 = length - 1 - i64::from(value.scale);
    let weight: i64 = exponent.div_euclid(DECIMAL_DIGITS_PER_GROUP);
    let kept: i64 = length - (i64::from(value.scale) + weight * DECIMAL_DIGITS_PER_GROUP);
    let first: i64 = match usize::try_from(kept) {
        Ok(kept) if kept <= digits.len() => digits[..kept].parse::<i64>().unwrap_or(0),
        Ok(kept) => {
            let padded: String = format!("{digits:0<kept$}");
            padded.parse::<i64>().unwrap_or(0)
        }
        Err(_) => 0,
    };
    (weight, first)
}

/// The operand types `numeric_div` reads: integers as `bigint`, and decimals as they are; floats or other types are refused.
fn division_operands(arg_types: &[DataType]) -> Result<Vec<DataType>> {
    match arg_types {
        [dividend, divisor] => Ok(vec![operand(dividend)?, operand(divisor)?]),
        _ => Err(DataFusionError::Plan(
            "numeric_div takes two numerics".to_string(),
        )),
    }
}

/// The type `numeric_div` and `avg` read `data_type` as: an integer as `bigint`, a decimal as it is.
fn operand(data_type: &DataType) -> Result<DataType> {
    match data_type {
        DataType::Decimal128(..) | DataType::Decimal256(..) => Ok(data_type.clone()),
        DataType::Null => Ok(DataType::Int64),
        integer if integer.is_integer() => Ok(DataType::Int64),
        other => Err(DataFusionError::Plan(format!(
            "numeric_div does not take {other}"
        ))),
    }
}

/// The places a decimal or integer type holds.
fn decimal_scale(data_type: &DataType) -> Result<i8> {
    match data_type {
        DataType::Decimal128(_, scale) | DataType::Decimal256(_, scale) if *scale >= 0 => {
            Ok(*scale)
        }
        integer if integer.is_integer() => Ok(0),
        other => Err(DataFusionError::Plan(format!("avg does not take {other}"))),
    }
}

/// The number at `row` of `array`, a `bigint` or decimal array, a negative scale, as `1e3` is read, as its whole digits; none when it is NULL.
fn number(array: &ArrayRef, row: usize) -> Result<Option<Number>> {
    if array.is_null(row) {
        return Ok(None);
    }
    let at = |digits: BigInt, places: i8| match u32::try_from(places) {
        Ok(scale) => Number { digits, scale },
        Err(_) => Number {
            digits: digits * BigInt::from(10).pow(u32::from(places.unsigned_abs())),
            scale: 0,
        },
    };
    Ok(Some(match array.data_type() {
        DataType::Decimal128(_, places) => at(
            BigInt::from(array.as_primitive::<Decimal128Type>().value(row)),
            *places,
        ),
        DataType::Decimal256(_, places) => at(
            BigInt::from_signed_bytes_le(
                &array
                    .as_primitive::<Decimal256Type>()
                    .value(row)
                    .to_le_bytes(),
            ),
            *places,
        ),
        _ => {
            let integers: ArrayRef = cast(array, &DataType::Int64)?;
            Number {
                digits: BigInt::from(integers.as_primitive::<Int64Type>().value(row)),
                scale: 0,
            }
        }
    }))
}

/// `digits` as a 256-bit integer; refused with 22003 when it does not fit.
fn wide(digits: &BigInt) -> Result<i256> {
    let bytes: Vec<u8> = digits.to_signed_bytes_le();
    if bytes.len() > 32 {
        return Err(refused(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "numeric value out of range".to_string(),
        ));
    }
    let fill: u8 = match digits.sign() {
        Sign::Minus => 0xff,
        _ => 0,
    };
    let mut wide: [u8; 32] = [fill; 32];
    wide[..bytes.len()].copy_from_slice(&bytes);
    Ok(i256::from_le_bytes(wide))
}

/// DataFusion's own `avg`, which answers floats.
fn float_average() -> Arc<AggregateUDF> {
    avg_udaf()
}

/// Whether every argument is one value rather than a column.
fn all_scalar(args: &[ColumnarValue]) -> bool {
    args.iter()
        .all(|arg: &ColumnarValue| matches!(arg, ColumnarValue::Scalar(_)))
}

/// `answers` as one value when every argument was one, otherwise as a column.
fn answered(answers: ArrayRef, scalar: bool) -> Result<ColumnarValue> {
    Ok(match scalar {
        true => ColumnarValue::Scalar(ScalarValue::try_from_array(&answers, 0)?),
        false => ColumnarValue::Array(answers),
    })
}

/// `round(numeric)` and `round(numeric, places)`, and `trunc` likewise, as PostgreSQL's: the number rounded half away from zero, or truncated, to `places`, a constant, and kept a decimal with that many places, none when `places` is negative; any other, such as of a float, is DataFusion's.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct PostgresRound {
    pub(crate) signature: Signature,
    /// Whether it drops the places beyond the ones kept, as `trunc`, rather than rounding them.
    pub(crate) truncates: bool,
}

impl ScalarUDFImpl for PostgresRound {
    fn name(&self) -> &str {
        match self.truncates {
            true => "trunc",
            false => "round",
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        match arg_types {
            [value @ (DataType::Decimal128(..) | DataType::Decimal256(..))] => {
                Ok(vec![value.clone()])
            }
            [
                value @ (DataType::Decimal128(..) | DataType::Decimal256(..)),
                places,
            ] if places.is_integer() || *places == DataType::Null => {
                Ok(vec![value.clone(), DataType::Int64])
            }
            [value, rest @ ..] if rest.len() <= 1 => {
                let value: DataType = match value {
                    DataType::Float32 => DataType::Float32,
                    _ => DataType::Float64,
                };
                Ok(std::iter::once(value)
                    .chain(rest.iter().map(|_| DataType::Int64))
                    .collect())
            }
            _ => Err(DataFusionError::Plan(
                "round takes a number and, optionally, how many places to keep".to_string(),
            )),
        }
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        self.float().return_type(arg_types)
    }

    fn return_field_from_args(&self, args: ReturnFieldArgs) -> Result<FieldRef> {
        let places: Option<i64> = match args.scalar_arguments {
            [_] => Some(0),
            [_, Some(ScalarValue::Int64(Some(places)))] => Some(*places),
            _ => None,
        };
        match (args.arg_fields[0].data_type(), places) {
            (DataType::Decimal128(..), Some(places)) => Ok(Arc::new(Field::new(
                self.name(),
                DataType::Decimal128(DECIMAL128_MAX_PRECISION, kept_places(places)?),
                true,
            ))),
            (DataType::Decimal256(..), Some(places)) => Ok(Arc::new(Field::new(
                self.name(),
                DataType::Decimal256(NUMERIC_PRECISION, kept_places(places)?),
                true,
            ))),
            _ => self.float().inner().return_field_from_args(args),
        }
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let (precision, kept): (u8, i8) = match args.return_field.data_type() {
            DataType::Decimal128(precision, kept) | DataType::Decimal256(precision, kept)
                if matches!(
                    args.args[0].data_type(),
                    DataType::Decimal128(..) | DataType::Decimal256(..)
                ) =>
            {
                (*precision, *kept)
            }
            _ => return self.float().invoke_with_args(args),
        };
        let places: i64 = match args.args.get(1) {
            Some(ColumnarValue::Scalar(ScalarValue::Int64(Some(places)))) => *places,
            _ => 0,
        };
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args[..1])?;
        let kept_scale: u32 = u32::from(kept.unsigned_abs());
        let rounded: Vec<Option<BigInt>> = (0..arrays[0].len())
            .map(|row: usize| {
                number(&arrays[0], row)?
                    .map(|value: Number| {
                        rounded_to(&value, places, kept_scale, precision, self.truncates)
                    })
                    .transpose()
            })
            .collect::<Result<Vec<Option<BigInt>>>>()?;
        let answers: ArrayRef = match args.return_field.data_type() {
            DataType::Decimal128(..) => Arc::new(
                rounded
                    .iter()
                    .map(|digits: &Option<BigInt>| {
                        digits
                            .as_ref()
                            .and_then(|digits| i128::try_from(digits).ok())
                    })
                    .collect::<Decimal128Array>()
                    .with_precision_and_scale(precision, kept)?,
            ),
            _ => Arc::new(
                rounded
                    .iter()
                    .map(|digits: &Option<BigInt>| digits.as_ref().map(wide).transpose())
                    .collect::<Result<Decimal256Array>>()?
                    .with_precision_and_scale(precision, kept)?,
            ),
        };
        answered(answers, scalar)
    }
}

/// `value` rounded half away from zero, or truncated when `truncates`, at `places` after the point, before it when negative, as digits at `kept` places; refused with 22003 beyond `precision` digits.
fn rounded_to(
    value: &Number,
    places: i64,
    kept: u32,
    precision: u8,
    truncates: bool,
) -> Result<BigInt> {
    let ten: BigInt = BigInt::from(10);
    let dropped: i64 = i64::from(value.scale) - places;
    let at_places: BigInt = match u32::try_from(dropped) {
        Ok(dropped) => {
            let factor: BigInt = ten.pow(dropped);
            let truncated: BigInt = &value.digits / &factor;
            let remainder: BigInt = &value.digits % &factor;
            match !truncates && remainder.magnitude() * 2u32 >= *factor.magnitude() {
                true if value.digits.sign() == Sign::Minus => truncated - 1,
                true => truncated + 1,
                false => truncated,
            }
        }
        Err(_) => &value.digits * ten.pow(u32::try_from(-dropped).unwrap_or(0)),
    };
    let shift: i64 = i64::from(kept) - places;
    let digits: BigInt = match u32::try_from(shift) {
        Ok(shift) => at_places * ten.pow(shift),
        Err(_) => at_places,
    };
    if *digits.magnitude() >= *ten.pow(u32::from(precision)).magnitude() {
        return Err(refused(
            NUMERIC_VALUE_OUT_OF_RANGE,
            "numeric value out of range".to_string(),
        ));
    }
    Ok(digits)
}

/// The places `round` keeps for `places`: as many, or none when negative; refused beyond what a decimal holds.
fn kept_places(places: i64) -> Result<i8> {
    i8::try_from(places.max(0)).map_err(|_| {
        refused(
            FEATURE_NOT_SUPPORTED,
            format!("dev rounds a numeric to at most 76 places, not {places}"),
        )
    })
}

impl PostgresRound {
    /// DataFusion's own `round` or `trunc`, which answers floats.
    fn float(&self) -> Arc<ScalarUDF> {
        match self.truncates {
            true => trunc(),
            false => round(),
        }
    }
}

/// `numeric(x)`, a cast to an unconstrained `numeric`, as `CAST(1.5 AS numeric)` is rewritten: it keeps the places of the number it casts, as PostgreSQL's does, where DataFusion's gives 10. A decimal keeps its scale and an integer gets none; any other value, such as text, gets DataFusion's 10.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericCast {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericCast {
    fn name(&self) -> &str {
        NUMERIC_CAST
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        Ok(match arg_types {
            [DataType::Decimal128(_, scale)] => {
                DataType::Decimal128(DECIMAL128_MAX_PRECISION, *scale)
            }
            [DataType::Decimal256(_, scale)] => DataType::Decimal256(NUMERIC_PRECISION, *scale),
            [integer] if integer.is_integer() || *integer == DataType::Null => {
                DataType::Decimal128(DECIMAL128_MAX_PRECISION, 0)
            }
            _ => DataType::Decimal128(DECIMAL128_MAX_PRECISION, DECIMAL_DEFAULT_SCALE),
        })
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        args.args[0].cast_to(args.return_field.data_type(), None)
    }
}
