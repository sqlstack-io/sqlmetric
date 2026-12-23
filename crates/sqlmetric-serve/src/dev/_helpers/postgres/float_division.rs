//! `NonZero`: a float division's divisor, refused with PostgreSQL's 22012 when a row's is zero and its dividend is not NaN. PostgreSQL refuses `x / 0` for `real` and `double precision` as for integers, where DataFusion answers Infinity or NaN; dev divides a float by `sqlmetric_nonzero(dividend, divisor)` so it refuses as PostgreSQL does. A NaN divided by zero is NaN, as PostgreSQL's `float8div` answers it.

use std::num::FpCategory;

use datafusion::arrow::array::{ArrayRef, AsArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Float64Type};
use datafusion::common::Result;
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused};
use crate::dev::constants::{DIVISION_BY_ZERO, NONZERO};

/// `sqlmetric_nonzero(dividend, divisor)`, the divisor; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct NonZero {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for NonZero {
    fn name(&self) -> &str {
        NONZERO
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        Ok(arg_types.get(1).cloned().unwrap_or(DataType::Null))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let dividends: ArrayRef = cast(&arrays[0], &DataType::Float64)?;
        let divisors: ArrayRef = cast(&arrays[1], &DataType::Float64)?;
        let refused_row: bool = dividends
            .as_primitive::<Float64Type>()
            .iter()
            .zip(divisors.as_primitive::<Float64Type>())
            .any(|(dividend, divisor): (Option<f64>, Option<f64>)| {
                divisor.is_some_and(|divisor: f64| divisor.classify() == FpCategory::Zero)
                    && !dividend.is_some_and(f64::is_nan)
            });
        if refused_row {
            return Err(refused(DIVISION_BY_ZERO, "division by zero".to_owned()));
        }
        answered(arrays[1].clone(), scalar)
    }
}
