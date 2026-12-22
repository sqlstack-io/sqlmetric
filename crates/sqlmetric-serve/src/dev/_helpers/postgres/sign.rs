//! `sign`, which DataFusion lacks, typed as PostgreSQL's: `numeric` for a numeric, `double precision` for any other number.

use std::sync::Arc;

use datafusion::arrow::array::{ArrayRef, Decimal128Array, Float64Array};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

/// The precision and scale of `sign`'s numeric answer, -1, 0 or 1.
const SIGN_DIGITS: (u8, i8) = (1, 0);

/// `sign(numeric)` and `sign(double precision)`: -1, 0 or 1 by the sign of the number, NaN reading as 0 as in PostgreSQL's `float8` comparison, and NULL for NULL.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct PostgresSign {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for PostgresSign {
    fn name(&self) -> &str {
        "sign"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>, DataFusionError> {
        match arg_types {
            [DataType::Decimal128(precision, scale)] => {
                Ok(vec![DataType::Decimal128(*precision, *scale)])
            }
            [number] if number.is_numeric() || number.is_null() => Ok(vec![DataType::Float64]),
            _ => Err(DataFusionError::Plan(
                "function sign takes one number".to_string(),
            )),
        }
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(match arg_types {
            [DataType::Decimal128(..)] => DataType::Decimal128(SIGN_DIGITS.0, SIGN_DIGITS.1),
            _ => DataType::Float64,
        })
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let scalar: bool = matches!(args.args[0], ColumnarValue::Scalar(_));
        let numbers: &ArrayRef = &ColumnarValue::values_to_arrays(&args.args)?[0];
        let signs: ArrayRef = match numbers.data_type() {
            DataType::Decimal128(..) => Arc::new(
                numbers
                    .as_any()
                    .downcast_ref::<Decimal128Array>()
                    .ok_or_else(|| DataFusionError::Internal("sign expects a numeric".to_string()))?
                    .iter()
                    .map(|number: Option<i128>| number.map(i128::signum))
                    .collect::<Decimal128Array>()
                    .with_precision_and_scale(SIGN_DIGITS.0, SIGN_DIGITS.1)?,
            ),
            _ => {
                let numbers: ArrayRef = cast(numbers, &DataType::Float64)?;
                Arc::new(
                    numbers
                        .as_any()
                        .downcast_ref::<Float64Array>()
                        .ok_or_else(|| {
                            DataFusionError::Internal("sign expects a number".to_string())
                        })?
                        .iter()
                        .map(|number: Option<f64>| number.map(float_sign))
                        .collect::<Float64Array>(),
                )
            }
        };
        Ok(if scalar {
            ColumnarValue::Scalar(ScalarValue::try_from_array(&signs, 0)?)
        } else {
            ColumnarValue::Array(signs)
        })
    }
}

/// The sign of `number`: 1 above zero, -1 below it, and 0 for zero or NaN.
fn float_sign(number: f64) -> f64 {
    match number.partial_cmp(&f64::default()) {
        Some(std::cmp::Ordering::Greater) => 1.0,
        Some(std::cmp::Ordering::Less) => -1.0,
        _ => 0.0,
    }
}
