//! PostgreSQL's `numeric` division and `avg`: each quotient is rounded to the scale PostgreSQL's `select_div_scale` picks for its row, so its value is PostgreSQL's, and held at `NUMERIC_SCALE` places in a `Decimal256`. A row whose quotient needs more places, or more integer digits than the type leaves, is refused rather than rounded. `numeric_div_scale` and `avg_scale` give each row's scale, which `numeric_display` writes the top-level values with.

use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, Decimal128Array, Decimal256Array, Int32Array, Int64Array,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{
    DECIMAL128_MAX_PRECISION, DataType, Decimal128Type, Decimal256Type, Field, FieldRef, Int32Type,
    Int64Type, i256,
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

use crate::dev::_helpers::postgres::integer_cast_rule::round_half_even;
use crate::dev::_helpers::postgres::planners::postgres_type_name;
use crate::dev::constants::{
    AVG, DECIMAL_DIGITS_PER_GROUP, DIVISION_ARGS, DIVISION_BY_ZERO, DIVISION_OPERATION,
    FEATURE_NOT_SUPPORTED, LEAST_DIVISION_DIGITS, MAX_DISPLAY_SCALE, NUMERIC_DIVISION,
    NUMERIC_MULTIPLICATION, NUMERIC_PRECISION, NUMERIC_SCALE, NUMERIC_VALUE_OUT_OF_RANGE,
    SCALED_AVG_ARGS, UNDEFINED_FUNCTION, UNSIGNED_DIGITS, WIDE_BYTES,
};
use crate::dev::errors::PostgresError;
use crate::dev::models::Number;

/// `numeric_div(numeric, numeric)`, PostgreSQL's `/` between two `numeric`s, or a `numeric` and an integer: the quotient rounded half away from zero to the row's `select_div_scale`. `numeric_div(numeric, numeric, scale, scale)` reads each operand at its row's display scale, as `NumericScales` passes them for an operand that is itself a division's or an `avg`'s result; without them such an operand is refused, since its display scale decides the quotient's.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericDivision {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericDivision {
    fn name(&self) -> &str {
        NUMERIC_DIVISION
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
        known_scales(&arrays)?;
        let quotients: Decimal256Array = (0..arrays[0].len())
            .map(|row: usize| match operands(&arrays, row)? {
                Some((dividend, divisor)) => Ok(Some(held(&quotient(&dividend, &divisor)?)?)),
                None => Ok(None),
            })
            .collect::<Result<Decimal256Array>>()?
            .with_precision_and_scale(NUMERIC_PRECISION, NUMERIC_SCALE)?;
        answered(Arc::new(quotients), scalar)
    }
}

/// `sqlmetric_numeric_mul(numeric, numeric)`, `*` with a division's or an `avg`'s result, which DataFusion cannot plan at `NUMERIC_SCALE` places on both sides: the exact product, held at `NUMERIC_SCALE` places as `held` holds it, refused rather than rounded when it needs more.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NumericMultiplication {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NumericMultiplication {
    fn name(&self) -> &str {
        NUMERIC_MULTIPLICATION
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
        let products: Decimal256Array = (0..arrays[0].len())
            .map(|row: usize| product_row(&arrays, row))
            .collect::<Result<Decimal256Array>>()?
            .with_precision_and_scale(NUMERIC_PRECISION, NUMERIC_SCALE)?;
        answered(Arc::new(products), scalar)
    }
}

/// The product of `arrays`' two numbers at `row`, held as `held` holds it with its trailing zeros dropped first; none when either is NULL.
fn product_row(arrays: &[ArrayRef], row: usize) -> Result<Option<i256>> {
    let (Some(left), Some(right)) = (number(&arrays[0], row)?, number(&arrays[1], row)?) else {
        return Ok(None);
    };
    let mut product: Number = Number {
        digits: left.digits * right.digits,
        scale: left.scale + right.scale,
    };
    let ten: BigInt = BigInt::from(10);
    while product.scale > 0 && (&product.digits % &ten) == BigInt::ZERO {
        product.digits /= &ten;
        product.scale -= 1;
    }
    Ok(Some(held(&product)?))
}

/// `sqlmetric_numeric_div_scale(numeric, numeric)`, the scale `numeric_div` rounds each row's quotient to, as PostgreSQL writes it, with the operands' display scales after them as `numeric_div` takes them.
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
        known_scales(&arrays)?;
        let scales: Int32Array = (0..arrays[0].len())
            .map(|row: usize| match operands(&arrays, row)? {
                Some((dividend, divisor)) => Ok(Some(division_scale(&dividend, &divisor))),
                None => Ok(None),
            })
            .collect::<Result<Int32Array>>()?;
        answered(Arc::new(scales), scalar)
    }
}

/// `avg`, as PostgreSQL's: of integers or `numeric`s, their sum divided by their count as `numeric_div` divides; of floats, DataFusion's. `avg(numeric, scale)` takes each row's display scale after it, as `NumericScales` passes it, and divides a sum written with the greatest of its rows' scales, as PostgreSQL's sum is.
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
            false => AVG,
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        match arg_types {
            [argument] if exact(argument) => Ok(vec![operand(argument)?]),
            [argument, _] if exact(argument) => Ok(vec![operand(argument)?, DataType::Int32]),
            [DataType::Float16 | DataType::Float32 | DataType::Float64] => {
                Ok(vec![DataType::Float64])
            }
            [other] => Ok(vec![other.clone()]),
            _ => Err(DataFusionError::Plan("avg takes one argument".to_string())),
        }
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        match (arg_types, self.scale) {
            ([argument] | [argument, _], true) if exact(argument) => Ok(DataType::Int32),
            ([argument] | [argument, _], false) if exact(argument) => Ok(numeric_type()),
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
                distinct: acc_args.is_distinct.then(HashSet::new),
                display_scales: (acc_args.exprs.len() == SCALED_AVG_ARGS).then(BTreeMap::new),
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
            Some(argument) if exact(argument) && args.is_distinct => {
                Ok(vec![Arc::new(Field::new_list(
                    format!("{}[distinct]", args.name),
                    Field::new_list_field(
                        DataType::Decimal256(NUMERIC_PRECISION, decimal_scale(argument)?),
                        true,
                    ),
                    true,
                ))])
            }
            Some(argument) if exact(argument) => {
                let mut fields: Vec<FieldRef> = vec![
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
                ];
                if args.input_fields.len() == SCALED_AVG_ARGS {
                    fields.push(Arc::new(Field::new(
                        format!("{}[display_scale]", args.name),
                        DataType::Int32,
                        true,
                    )));
                }
                Ok(fields)
            }
            _ => float_average().inner().state_fields(args),
        }
    }
}

/// The running sum, at `scale` places, and count of an `avg` of integers or `numeric`s; for `avg(DISTINCT ...)`, the values seen, which the sum and count then come from; and, when each row's display scale is passed, how many rows hold each, so a row leaving a sliding window frame takes its scale with it.
#[derive(Debug)]
struct ExactAverage {
    sum: BigInt,
    count: i64,
    scale: i8,
    answers_scale: bool,
    distinct: Option<HashSet<BigInt>>,
    display_scales: Option<BTreeMap<u32, i64>>,
}

impl ExactAverage {
    /// The greatest display scale among the rows held, 0 when none is; none when no scales are passed.
    fn display_scale(&self) -> Option<u32> {
        self.display_scales
            .as_ref()
            .map(|scales: &BTreeMap<u32, i64>| scales.keys().next_back().copied().unwrap_or(0))
    }
}

impl Accumulator for ExactAverage {
    fn update_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        for row in 0..values[0].len() {
            if let Some(value) = number(&values[0], row)? {
                self.add(value.digits);
                if let (Some(display_scales), Some(scales)) =
                    (&mut self.display_scales, values.get(1))
                {
                    *display_scales.entry(scale_at(scales, row)).or_insert(0) += 1;
                }
            }
        }
        Ok(())
    }

    fn retract_batch(&mut self, values: &[ArrayRef]) -> Result<()> {
        for row in 0..values[0].len() {
            if let Some(value) = number(&values[0], row)? {
                self.sum -= value.digits;
                self.count -= 1;
                if let (Some(display_scales), Some(scales)) =
                    (&mut self.display_scales, values.get(1))
                {
                    let scale: u32 = scale_at(scales, row);
                    if let Some(rows) = display_scales.get_mut(&scale) {
                        *rows -= 1;
                        if *rows <= 0 {
                            display_scales.remove(&scale);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn supports_retract_batch(&self) -> bool {
        self.distinct.is_none()
    }

    fn merge_batch(&mut self, states: &[ArrayRef]) -> Result<()> {
        if self.distinct.is_some() {
            let lists = states[0].as_list::<i32>();
            for row in 0..lists.len() {
                let seen: ArrayRef = lists.value(row);
                self.update_batch(&[seen])?;
            }
            return Ok(());
        }
        let counts: &Int64Array = states[1].as_primitive::<Int64Type>();
        for row in 0..states[0].len() {
            if let Some(sum) = number(&states[0], row)? {
                self.sum += sum.digits;
            }
            self.count += counts.value(row);
            if let (Some(display_scales), Some(scales)) = (&mut self.display_scales, states.get(2))
            {
                *display_scales.entry(scale_at(scales, row)).or_insert(0) += 1;
            }
        }
        Ok(())
    }

    fn state(&mut self) -> Result<Vec<ScalarValue>> {
        let Some(seen) = &self.distinct else {
            let mut state: Vec<ScalarValue> = vec![
                ScalarValue::Decimal256(Some(wide(&self.sum)?), NUMERIC_PRECISION, self.scale),
                ScalarValue::Int64(Some(self.count)),
            ];
            if let Some(display_scale) = self.display_scale() {
                state.push(ScalarValue::Int32(Some(
                    i32::try_from(display_scale).unwrap_or(MAX_DISPLAY_SCALE),
                )));
            }
            return Ok(state);
        };
        let values: Vec<ScalarValue> = seen
            .iter()
            .map(|digits: &BigInt| {
                Ok(ScalarValue::Decimal256(
                    Some(wide(digits)?),
                    NUMERIC_PRECISION,
                    self.scale,
                ))
            })
            .collect::<Result<Vec<ScalarValue>>>()?;
        Ok(vec![ScalarValue::List(ScalarValue::new_list_nullable(
            &values,
            &DataType::Decimal256(NUMERIC_PRECISION, self.scale),
        ))])
    }

    fn evaluate(&mut self) -> Result<ScalarValue> {
        let mut sum: Number = Number {
            digits: self.sum.clone(),
            scale: u32::from(self.scale.unsigned_abs()),
        };
        if let Some(display_scale) = self.display_scale() {
            sum = rescaled(sum, display_scale);
        }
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
        let seen: usize = self.distinct.as_ref().map_or(0, |seen: &HashSet<BigInt>| {
            seen.iter()
                .map(|digits: &BigInt| digits.bits().div_ceil(8) as usize)
                .sum()
        });
        size_of_val(self) + self.sum.bits().div_ceil(8) as usize + seen
    }
}

impl ExactAverage {
    /// Counts `digits` into the average, once for each distinct value when it is `avg(DISTINCT ...)`.
    fn add(&mut self, digits: BigInt) {
        if let Some(seen) = &mut self.distinct
            && !seen.insert(digits.clone())
        {
            return;
        }
        self.sum += digits;
        self.count += 1;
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

/// Whether `data_type` holds a division's or an `avg`'s result, or one computed from it by multiplying, adding or subtracting, or a list of them: a `Decimal256` of `NUMERIC_SCALE` places or more, whose display scale dev does not carry.
pub(crate) fn unscaled(data_type: &DataType) -> bool {
    match data_type {
        DataType::Decimal256(_, scale) => *scale >= NUMERIC_SCALE,
        DataType::List(element) | DataType::LargeList(element) => unscaled(element.data_type()),
        _ => false,
    }
}

/// The refusal of `operation` over a division's or an `avg`'s result, whose answer PostgreSQL scales by that result's display scale, which dev does not carry.
pub(crate) fn unknown_scale_message(operation: &str) -> String {
    format!(
        "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's {operation} of one depends on; this statement is refused"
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

/// The operand types `numeric_div` reads: integers as `bigint`, and decimals as they are, then each operand's display scale as an `integer` when it is passed; floats or other types are refused.
fn division_operands(arg_types: &[DataType]) -> Result<Vec<DataType>> {
    match arg_types {
        [dividend, divisor] => Ok(vec![operand(dividend)?, operand(divisor)?]),
        [dividend, divisor, _, _] => Ok(vec![
            operand(dividend)?,
            operand(divisor)?,
            DataType::Int32,
            DataType::Int32,
        ]),
        _ => Err(DataFusionError::Plan(
            "numeric_div takes two numerics".to_string(),
        )),
    }
}

/// The type `numeric_div` and `avg` read `data_type` as: an integer as `bigint`, an unsigned `bigint` as a decimal of its 20 digits, a decimal as it is.
fn operand(data_type: &DataType) -> Result<DataType> {
    match data_type {
        DataType::Decimal128(..) | DataType::Decimal256(..) => Ok(data_type.clone()),
        DataType::Null => Ok(DataType::Int64),
        DataType::UInt64 => Ok(DataType::Decimal128(UNSIGNED_DIGITS, 0)),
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
pub(crate) fn number(array: &ArrayRef, row: usize) -> Result<Option<Number>> {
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

/// The two operands of a division at `row` of `arrays`, each read at its display scale when `arrays` holds them after the operands; none when either is NULL.
fn operands(arrays: &[ArrayRef], row: usize) -> Result<Option<(Number, Number)>> {
    let (Some(dividend), Some(divisor)) = (number(&arrays[0], row)?, number(&arrays[1], row)?)
    else {
        return Ok(None);
    };
    let [_, _, dividend_scale, divisor_scale] = arrays else {
        return Ok(Some((dividend, divisor)));
    };
    Ok(Some((
        at_display_scale(dividend, dividend_scale, row),
        at_display_scale(divisor, divisor_scale, row),
    )))
}

/// Refuses a division with an operand held at `NUMERIC_SCALE` places, a division's or an `avg`'s result, whose display scale `arrays` does not pass, since PostgreSQL's quotient depends on it.
fn known_scales(arrays: &[ArrayRef]) -> Result<()> {
    if arrays.len() == DIVISION_ARGS
        && arrays
            .iter()
            .any(|array: &ArrayRef| unscaled(array.data_type()))
    {
        return Err(refused(
            FEATURE_NOT_SUPPORTED,
            unknown_scale_message(DIVISION_OPERATION),
        ));
    }
    Ok(())
}

/// `value` written with the display scale at `row` of `scales`, as PostgreSQL holds it: its places beyond that scale are zeros, which are dropped, and places it lacks are added as zeros. `value` as it is when the scale is NULL, or when dropping places would change it.
pub(crate) fn at_display_scale(value: Number, scales: &ArrayRef, row: usize) -> Number {
    let Some(scales) = scales.as_primitive_opt::<Int32Type>() else {
        return value;
    };
    if scales.is_null(row) {
        return value;
    }
    rescaled(value, u32::try_from(scales.value(row)).unwrap_or(0))
}

/// `value` with `scale` places: places beyond it dropped when they are zeros, places it lacks added as zeros; `value` as it is when dropping places would change it.
pub(crate) fn rescaled(value: Number, scale: u32) -> Number {
    let ten: BigInt = BigInt::from(10);
    if scale >= value.scale {
        return Number {
            digits: value.digits * ten.pow(scale - value.scale),
            scale,
        };
    }
    let factor: BigInt = ten.pow(value.scale - scale);
    if (&value.digits % &factor) != BigInt::ZERO {
        return value;
    }
    Number {
        digits: value.digits / factor,
        scale,
    }
}

/// The display scale at `row` of `scales`, an `integer` column; 0 when it is NULL.
fn scale_at(scales: &ArrayRef, row: usize) -> u32 {
    match scales.as_primitive_opt::<Int32Type>() {
        Some(scales) if scales.is_valid(row) => u32::try_from(scales.value(row)).unwrap_or(0),
        _ => 0,
    }
}

/// `digits` as a 256-bit integer; refused with 22003 when it does not fit.
pub(crate) fn wide(digits: &BigInt) -> Result<i256> {
    let bytes: Vec<u8> = digits.to_signed_bytes_le();
    if bytes.len() > WIDE_BYTES {
        return Err(out_of_range());
    }
    let fill: u8 = match digits.sign() {
        Sign::Minus => 0xff,
        _ => 0,
    };
    let mut wide: [u8; WIDE_BYTES] = [fill; WIDE_BYTES];
    wide[..bytes.len()].copy_from_slice(&bytes);
    Ok(i256::from_le_bytes(wide))
}

/// DataFusion's own `avg`, which answers floats.
fn float_average() -> Arc<AggregateUDF> {
    avg_udaf()
}

/// Whether every argument is one value rather than a column.
pub(crate) fn all_scalar(args: &[ColumnarValue]) -> bool {
    args.iter()
        .all(|arg: &ColumnarValue| matches!(arg, ColumnarValue::Scalar(_)))
}

/// `answers` as one value when every argument was one, otherwise as a column.
pub(crate) fn answered(answers: ArrayRef, scalar: bool) -> Result<ColumnarValue> {
    Ok(match scalar {
        true => ColumnarValue::Scalar(ScalarValue::try_from_array(&answers, 0)?),
        false => ColumnarValue::Array(answers),
    })
}

/// `round(numeric)` and `round(numeric, places)`, and `trunc` likewise, as PostgreSQL's: the number rounded half away from zero, or truncated, to `places`, a constant, and kept a decimal with that many places, none when `places` is negative, NULL when it is NULL; an integer with `places` as a `numeric`; any other number as a `double precision`, rounded half to even as PostgreSQL's `rint`, refused with 42883 when given places, as PostgreSQL has no such function; places read from a column are DataFusion's.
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
            [value, places]
                if value.is_integer() && (places.is_integer() || *places == DataType::Null) =>
            {
                Ok(vec![
                    DataType::Decimal128(DECIMAL128_MAX_PRECISION, 0),
                    DataType::Int64,
                ])
            }
            [_] => Ok(vec![DataType::Float64]),
            [value, places] => Err(refused(
                UNDEFINED_FUNCTION,
                format!(
                    "function {}({}, {}) does not exist",
                    self.name(),
                    postgres_type_name(value),
                    postgres_type_name(places)
                ),
            )),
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
        let places: i64 = match args.args.get(1) {
            None => 0,
            Some(ColumnarValue::Scalar(ScalarValue::Int64(Some(places)))) => *places,
            Some(ColumnarValue::Scalar(places)) if places.is_null() => {
                return Ok(ColumnarValue::Scalar(ScalarValue::try_from(
                    args.return_field.data_type(),
                )?));
            }
            Some(_) => return self.float().invoke_with_args(args),
        };
        let (precision, kept): (u8, i8) = match args.return_field.data_type() {
            DataType::Decimal128(precision, kept) | DataType::Decimal256(precision, kept)
                if matches!(
                    args.args[0].data_type(),
                    DataType::Decimal128(..) | DataType::Decimal256(..)
                ) =>
            {
                (*precision, *kept)
            }
            _ if self.truncates => return self.float().invoke_with_args(args),
            _ => return round_half_even().invoke_with_args(args),
        };
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args[..1])?;
        let rounding: Rounding = Rounding {
            places,
            kept: u32::from(kept.unsigned_abs()),
            precision,
            truncates: self.truncates,
        };
        let rounded: Vec<Option<BigInt>> = (0..arrays[0].len())
            .map(|row: usize| rounding.row(&arrays[0], row))
            .collect::<Result<Vec<Option<BigInt>>>>()?;
        let answers: ArrayRef = match args.return_field.data_type() {
            DataType::Decimal128(..) => Arc::new(
                rounded
                    .iter()
                    .map(|digits: &Option<BigInt>| digits.as_ref().map(narrow).transpose())
                    .collect::<Result<Decimal128Array>>()?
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

/// How `round` or `trunc` rounds each value: to `places` after the point, before it when negative, truncating rather than rounding half away from zero when `truncates`, as digits at `kept` places of at most `precision` digits.
struct Rounding {
    places: i64,
    kept: u32,
    precision: u8,
    truncates: bool,
}

impl Rounding {
    /// The value at `row` of `values` rounded; none when it is NULL.
    fn row(&self, values: &ArrayRef, row: usize) -> Result<Option<BigInt>> {
        number(values, row)?
            .map(|value: Number| self.rounded(&value))
            .transpose()
    }

    /// `value` rounded; refused with 22003 beyond `precision` digits.
    fn rounded(&self, value: &Number) -> Result<BigInt> {
        let ten: BigInt = BigInt::from(10);
        let dropped: i64 = i64::from(value.scale) - self.places;
        let at_places: BigInt = match u32::try_from(dropped) {
            Ok(dropped) => {
                let factor: BigInt = ten.pow(dropped);
                let truncated: BigInt = &value.digits / &factor;
                let remainder: BigInt = &value.digits % &factor;
                match !self.truncates && remainder.magnitude() * 2u32 >= *factor.magnitude() {
                    true if value.digits.sign() == Sign::Minus => truncated - 1,
                    true => truncated + 1,
                    false => truncated,
                }
            }
            Err(_) => &value.digits * ten.pow(u32::try_from(-dropped).unwrap_or(0)),
        };
        let shift: i64 = i64::from(self.kept) - self.places;
        let digits: BigInt = match u32::try_from(shift) {
            Ok(shift) => at_places * ten.pow(shift),
            Err(_) => at_places,
        };
        if *digits.magnitude() >= *ten.pow(u32::from(self.precision)).magnitude() {
            return Err(out_of_range());
        }
        Ok(digits)
    }
}

/// `digits` as a 128-bit integer; refused with 22003 when it does not fit.
fn narrow(digits: &BigInt) -> Result<i128> {
    i128::try_from(digits).map_err(|_| out_of_range())
}

/// PostgreSQL's error for a number beyond its type.
fn out_of_range() -> DataFusionError {
    refused(
        NUMERIC_VALUE_OUT_OF_RANGE,
        "numeric value out of range".to_string(),
    )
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
