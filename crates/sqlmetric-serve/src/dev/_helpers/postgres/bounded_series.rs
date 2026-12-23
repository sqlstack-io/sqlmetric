//! `BoundedSeries`: DataFusion's `generate_series`, which answers each row's series as one list held in memory, refused with PostgreSQL's 54000 when the lists one call answers would hold more than `MAX_SERIES_VALUES`, so a series such as `generate_series(1, 300000000)` stops with a named error rather than the server running out of memory.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Int64Type, IntervalMonthDayNanoType, TimeUnit};
use datafusion::common::{DataFusionError, Result};
use datafusion::logical_expr::{
    ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature,
};

use crate::dev::constants::{
    INVALID_PARAMETER_VALUE, MAX_SERIES_VALUES, NANOSECONDS_PER_DAY, PROGRAM_LIMIT_EXCEEDED,
    SHORTEST_MONTH_DAYS, ZERO_STEP,
};
use crate::dev::errors::PostgresError;

/// `generate_series` as `series`, DataFusion's, answers it, refused beyond `MAX_SERIES_VALUES`.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct BoundedSeries {
    pub(crate) series: Arc<ScalarUDF>,
}

impl ScalarUDFImpl for BoundedSeries {
    fn name(&self) -> &str {
        self.series.name()
    }

    fn signature(&self) -> &Signature {
        self.series.signature()
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        self.series.return_type(arg_types)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let bounds: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let values: u128 = series_values(&bounds)?;
        if values > MAX_SERIES_VALUES {
            return Err(DataFusionError::External(Box::new(PostgresError {
                code: PROGRAM_LIMIT_EXCEEDED,
                message: series_limit_message(values),
            })));
        }
        self.series.invoke_with_args(args)
    }
}

/// Why a series of `values` values is refused: past `MAX_SERIES_VALUES`, dev would hold it in memory, or compute rows a client cannot cancel.
pub(crate) fn series_limit_message(values: u128) -> String {
    format!(
        "sqlmetric dev answers a generate_series of at most {MAX_SERIES_VALUES} values; this one has {values}"
    )
}

/// How many values the series of each row of `bounds` hold together, at least: integer bounds and step as given, the stop alone counting from 0, and dates and timestamps in nanoseconds, a month of the step counted as `SHORTEST_MONTH_DAYS` days so no series is counted short. A row with a NULL bound or step counts none; a zero step is refused with 22023, as PostgreSQL refuses it.
fn series_values(bounds: &[ArrayRef]) -> Result<u128> {
    let (start, stop, step): (Option<&ArrayRef>, &ArrayRef, Option<&ArrayRef>) = match bounds {
        [stop] => (None, stop, None),
        [start, stop] => (Some(start), stop, None),
        [start, stop, step] => (Some(start), stop, Some(step)),
        _ => return Ok(0),
    };
    let temporal: bool = !matches!(stop.data_type(), DataType::Int64);
    let points = |bound: &ArrayRef| -> Result<ArrayRef> {
        match temporal {
            true => Ok(cast(
                &cast(bound, &DataType::Timestamp(TimeUnit::Nanosecond, None))?,
                &DataType::Int64,
            )?),
            false => Ok(Arc::clone(bound)),
        }
    };
    let stop: ArrayRef = points(stop)?;
    let start: Option<ArrayRef> = start.map(points).transpose()?;
    let mut total: u128 = 0;
    for row in 0..stop.len() {
        let first: Option<i64> = match &start {
            Some(start) => start
                .is_valid(row)
                .then(|| start.as_primitive::<Int64Type>().value(row)),
            None => Some(0),
        };
        let last: Option<i64> = stop
            .is_valid(row)
            .then(|| stop.as_primitive::<Int64Type>().value(row));
        let stride: Option<i128> = match (step, temporal) {
            (None, _) => Some(1),
            (Some(step), false) => step
                .is_valid(row)
                .then(|| i128::from(step.as_primitive::<Int64Type>().value(row))),
            (Some(step), true) => step.is_valid(row).then(|| {
                let interval = step.as_primitive::<IntervalMonthDayNanoType>().value(row);
                (i128::from(interval.months) * SHORTEST_MONTH_DAYS + i128::from(interval.days))
                    * NANOSECONDS_PER_DAY
                    + i128::from(interval.nanoseconds)
            }),
        };
        if let (Some(first), Some(last), Some(stride)) = (first, last, stride) {
            if stride == 0 {
                return Err(DataFusionError::External(Box::new(PostgresError {
                    code: INVALID_PARAMETER_VALUE,
                    message: ZERO_STEP.to_owned(),
                })));
            }
            let span: i128 = i128::from(last) - i128::from(first);
            if span == 0 || span.signum() == stride.signum() {
                total += (span / stride).unsigned_abs() + 1;
            }
        }
    }
    Ok(total)
}
