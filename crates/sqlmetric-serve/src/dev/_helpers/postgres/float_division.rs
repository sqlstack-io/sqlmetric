//! `NonZero`: a float division's divisor, refused with PostgreSQL's 22012 when a row's is zero. PostgreSQL refuses `x / 0` for `real` and `double precision` as for integers, where DataFusion answers Infinity or NaN; dev divides a float by `sqlmetric_nonzero(divisor)` so it refuses as PostgreSQL does.

use datafusion::arrow::array::{ArrayRef, AsArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Float64Type};
use datafusion::common::Result;
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused};
use crate::dev::constants::{DIVISION_BY_ZERO, NONZERO};

/// `sqlmetric_nonzero(x)`; see the module.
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
        Ok(arg_types.first().cloned().unwrap_or(DataType::Null))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let divisors: ArrayRef = cast(&arrays[0], &DataType::Float64)?;
        if divisors
            .as_primitive::<Float64Type>()
            .iter()
            .any(|divisor: Option<f64>| divisor == Some(0.0))
        {
            return Err(refused(DIVISION_BY_ZERO, "division by zero".to_owned()));
        }
        answered(arrays[0].clone(), scalar)
    }
}
