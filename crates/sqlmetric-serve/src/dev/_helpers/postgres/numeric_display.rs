//! `NumericDisplay`: a query's top-level `numeric` columns written with each row's display scale, as PostgreSQL writes them, such as `3.5000000000000000` for `7.0 / 2` and `1.50` for `'1.50'::numeric`. `NumericScales` carries each column's scale beside it; a last projection writes each value as text at its scale, marked `NUMERIC_METADATA` for dev's `numeric` encoder, and drops the scales. A top-level `Decimal256` without one is written at its column's scale when that is fewer than `NUMERIC_SCALE` places, and otherwise, as a value dev cannot trace the scale of, with as few places as hold its digits, so it reads as PostgreSQL's value, perhaps without PostgreSQL's trailing zeros.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, Int32Array, StringArray};
use datafusion::arrow::datatypes::{DataType, Decimal256Type, Field, FieldRef, Int32Type};
use datafusion::common::config::ConfigOptions;
use datafusion::common::{Column, DFSchemaRef, DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::expr::Cast;
use datafusion::logical_expr::{
    ColumnarValue, Expr, LogicalPlan, Projection, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDF,
    ScalarUDFImpl, Signature, Volatility, lit,
};
use datafusion::optimizer::AnalyzerRule;
use num_bigint::BigInt;

use crate::dev::_helpers::postgres::numeric_scales::{answers_rows, is_scale_column, scale_column};
use crate::dev::constants::{
    NUMERIC_METADATA, NUMERIC_PLAIN_TEXT, NUMERIC_PRECISION, NUMERIC_SCALE, NUMERIC_TEXT,
};

/// Writes a query's top-level `numeric` columns with each row's display scale; see the module.
#[derive(Debug)]
pub(crate) struct NumericDisplay;

impl AnalyzerRule for NumericDisplay {
    fn name(&self) -> &str {
        "sqlmetric_numeric_display"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        if !answers_rows(&plan) {
            return Ok(plan);
        }
        let schema: DFSchemaRef = Arc::clone(plan.schema());
        let rewritten: bool = schema.fields().iter().any(|field: &FieldRef| {
            is_scale_column(field.name()) || matches!(field.data_type(), DataType::Decimal256(..))
        });
        if !rewritten {
            return Ok(plan);
        }
        let mut expressions: Vec<Expr> = Vec::with_capacity(schema.fields().len());
        for (qualifier, field) in schema.iter() {
            if is_scale_column(field.name()) {
                continue;
            }
            let column: Column = Column::new(qualifier.cloned(), field.name());
            let scale: Option<Expr> = match (field.data_type(), scale_column(&column, &schema)) {
                (DataType::Decimal128(..) | DataType::Decimal256(..), Some(scale)) => {
                    Some(Expr::Column(scale))
                }
                (DataType::Decimal256(_, places), None) if *places < NUMERIC_SCALE => {
                    Some(lit(i32::from(*places)))
                }
                (DataType::Decimal256(..), None) => Some(lit(ScalarValue::Int32(None))),
                _ => None,
            };
            expressions.push(match scale {
                Some(scale) => numeric_text()
                    .call(vec![
                        widened(Expr::Column(column), field.data_type()),
                        scale,
                    ])
                    .alias_qualified(qualifier.cloned(), field.name()),
                None => Expr::Column(column),
            });
        }
        Ok(LogicalPlan::Projection(Projection::try_new(
            expressions,
            Arc::new(plan),
        )?))
    }
}

/// `value`, a decimal of `data_type`, as the `Decimal256` of its scale that `sqlmetric_numeric_text` reads, cast so here since the rules that call it run after DataFusion coerces arguments.
pub(crate) fn widened(value: Expr, data_type: &DataType) -> Expr {
    match data_type {
        DataType::Decimal128(_, places) => Expr::Cast(Cast::new(
            Box::new(value),
            DataType::Decimal256(NUMERIC_PRECISION, *places),
        )),
        _ => value,
    }
}

/// `sqlmetric_numeric_text`.
fn numeric_text() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericText {
        signature: Signature::user_defined(Volatility::Immutable),
        marked: true,
    }))
}

/// `sqlmetric_numeric_plain_text`, a `numeric` cast to text at its display scale.
pub(crate) fn numeric_plain_text() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericText {
        signature: Signature::user_defined(Volatility::Immutable),
        marked: false,
    }))
}

/// `sqlmetric_numeric_text(numeric, scale)`, a decimal written as PostgreSQL writes it at `scale` places, marked `NUMERIC_METADATA` for dev's `numeric` encoder when `marked`, as a column a query answers; unmarked, as `sqlmetric_numeric_plain_text`, it is the text a cast to text answers.
#[derive(Debug, Hash, PartialEq, Eq)]
struct NumericText {
    signature: Signature,
    marked: bool,
}

impl ScalarUDFImpl for NumericText {
    fn name(&self) -> &str {
        match self.marked {
            true => NUMERIC_TEXT,
            false => NUMERIC_PLAIN_TEXT,
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        match arg_types {
            [
                DataType::Decimal128(_, places) | DataType::Decimal256(_, places),
                _,
            ] => Ok(vec![
                DataType::Decimal256(NUMERIC_PRECISION, *places),
                DataType::Int32,
            ]),
            _ => Err(DataFusionError::Plan(format!(
                "{} takes a decimal and a scale",
                self.name()
            ))),
        }
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn return_field_from_args(&self, _args: ReturnFieldArgs) -> Result<FieldRef> {
        let field: Field = Field::new(self.name(), DataType::Utf8, true);
        Ok(Arc::new(match self.marked {
            true => field.with_metadata(HashMap::from([(
                NUMERIC_METADATA.to_string(),
                String::new(),
            )])),
            false => field,
        }))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = args
            .args
            .iter()
            .all(|arg: &ColumnarValue| matches!(arg, ColumnarValue::Scalar(_)));
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let held: u32 = match arrays[0].data_type() {
            DataType::Decimal256(_, places) => u32::from(places.max(&0).unsigned_abs()),
            _ => u32::from(NUMERIC_SCALE.unsigned_abs()),
        };
        let values = arrays[0].as_primitive::<Decimal256Type>();
        let scales: &Int32Array = arrays[1].as_primitive::<Int32Type>();
        let texts: StringArray = (0..values.len())
            .map(|row: usize| {
                if values.is_null(row) {
                    return None;
                }
                let digits: BigInt = BigInt::from_signed_bytes_le(&values.value(row).to_le_bytes());
                let scale: Option<u32> = match scales.is_null(row) {
                    true => None,
                    false => Some(u32::try_from(scales.value(row)).unwrap_or(held)),
                };
                Some(numeric_text_at(&digits, held, scale))
            })
            .collect();
        let texts: ArrayRef = Arc::new(texts);
        Ok(match scalar {
            true => ColumnarValue::Scalar(ScalarValue::try_from_array(&texts, 0)?),
            false => ColumnarValue::Array(texts),
        })
    }
}

/// `digits`, a number with `held` places, written as PostgreSQL writes it with `scale` places, zeros added where it holds fewer, or with as few as hold all its digits when `scale` is unknown; with all `held` places when dropping the others would change it.
pub(crate) fn numeric_text_at(digits: &BigInt, held: u32, scale: Option<u32>) -> String {
    if let Some(scale) = scale
        && scale > held
    {
        return numeric_text_at(
            &(digits * BigInt::from(10).pow(scale - held)),
            scale,
            Some(scale),
        );
    }
    let scale: u32 = scale.unwrap_or_else(|| {
        let ten: BigInt = BigInt::from(10);
        (0..held)
            .find(|places: &u32| (digits % ten.pow(held - places)) == BigInt::ZERO)
            .unwrap_or(held)
    });
    let dropped: BigInt = BigInt::from(10).pow(held - scale);
    let (digits, scale): (BigInt, u32) = match (digits % &dropped) == BigInt::ZERO {
        true => (digits / &dropped, scale),
        false => (digits.clone(), held),
    };
    let negative: bool = digits < BigInt::ZERO;
    let magnitude: String = digits.magnitude().to_string();
    let places: usize = usize::try_from(scale).unwrap_or(0);
    let padded: String = format!("{magnitude:0>width$}", width = places + 1);
    let (whole, fraction) = padded.split_at(padded.len() - places);
    let sign: &str = match negative {
        true => "-",
        false => "",
    };
    match fraction.is_empty() {
        true => format!("{sign}{whole}"),
        false => format!("{sign}{whole}.{fraction}"),
    }
}
