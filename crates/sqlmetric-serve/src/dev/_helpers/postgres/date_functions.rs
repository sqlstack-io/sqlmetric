//! `age` and `make_timestamp`, which DataFusion lacks, answering as PostgreSQL's do.

use std::sync::Arc;

use chrono::{Datelike, Months, NaiveDate, NaiveDateTime, NaiveTime, Timelike, Utc};
use datafusion::arrow::array::{
    Array, ArrayRef, Float64Array, Int64Array, IntervalMonthDayNanoArray, TimestampMicrosecondArray,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, IntervalMonthDayNano, IntervalUnit, TimeUnit};
use datafusion::common::{DataFusionError, ScalarValue};
use datafusion::logical_expr::{ColumnarValue, ScalarFunctionArgs, ScalarUDFImpl, Signature};

use crate::dev::constants::{
    FIRST_JULIAN_DAY, HOURS_PER_DAY, MAX_MINUTE, MAX_SECOND, MICROS_PER_SECOND, MINUTES_PER_HOUR,
    MONTHS_PER_YEAR, NANOS_PER_SECOND, SECONDS_PER_MINUTE,
};
use crate::dev::models::TimestampFields;

/// `age(timestamp, timestamp)`, the first less the second in years, months and days and then time, as PostgreSQL counts it, and `age(timestamp)`, from today's midnight.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct PostgresAge {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for PostgresAge {
    fn name(&self) -> &str {
        "age"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>, DataFusionError> {
        let instant = |data_type: &DataType| {
            matches!(
                data_type,
                DataType::Timestamp(..)
                    | DataType::Date32
                    | DataType::Date64
                    | DataType::Utf8
                    | DataType::Utf8View
                    | DataType::LargeUtf8
                    | DataType::Null
            )
        };
        if !(1..=2).contains(&arg_types.len()) || !arg_types.iter().all(instant) {
            return Err(DataFusionError::Plan(
                "function age takes one or two timestamps".to_string(),
            ));
        }
        Ok(vec![
            DataType::Timestamp(TimeUnit::Microsecond, None);
            arg_types.len()
        ])
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Interval(IntervalUnit::MonthDayNano))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let stamps: Vec<TimestampMicrosecondArray> = arrays
            .iter()
            .map(microsecond_stamps)
            .collect::<Result<Vec<TimestampMicrosecondArray>, DataFusionError>>()?;
        let today: NaiveDateTime = Utc::now().date_naive().and_time(NaiveTime::MIN);
        let ages: IntervalMonthDayNanoArray = (0..arrays[0].len())
            .map(|row: usize| match stamps.as_slice() {
                [only] => Some(age(today, stamp(only, row)?)),
                [later, earlier] => Some(age(stamp(later, row)?, stamp(earlier, row)?)),
                _ => None,
            })
            .collect();
        answered(Arc::new(ages), scalar)
    }
}

/// `make_timestamp(year, month, day, hour, min, sec)`, refusing a date or time out of range as PostgreSQL does, a negative year counting years before Christ.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct MakeTimestamp {
    pub(crate) signature: Signature,
}

impl ScalarUDFImpl for MakeTimestamp {
    fn name(&self) -> &str {
        "make_timestamp"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType, DataFusionError> {
        Ok(DataType::Timestamp(TimeUnit::Microsecond, None))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue, DataFusionError> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let (Some((seconds, fields)), Some(rows)) = (arrays.split_last(), arrays.first()) else {
            return Err(DataFusionError::Internal(
                "make_timestamp expects six arguments".to_string(),
            ));
        };
        let fields: Vec<Int64Array> = fields
            .iter()
            .map(integers)
            .collect::<Result<Vec<Int64Array>, DataFusionError>>()?;
        let seconds: ArrayRef = cast(seconds, &DataType::Float64)?;
        let seconds: &Float64Array =
            seconds
                .as_any()
                .downcast_ref::<Float64Array>()
                .ok_or_else(|| {
                    DataFusionError::Internal("make_timestamp expects seconds".to_string())
                })?;
        let stamps: TimestampMicrosecondArray = (0..rows.len())
            .map(|row: usize| made(&fields, seconds, row))
            .collect::<Result<TimestampMicrosecondArray, DataFusionError>>()?;
        answered(Arc::new(stamps), scalar)
    }
}

/// The timestamp row `row` of `fields`, year to minute, and `seconds` make, NULL when one is NULL.
fn made(
    fields: &[Int64Array],
    seconds: &Float64Array,
    row: usize,
) -> Result<Option<i64>, DataFusionError> {
    let values: Option<Vec<i64>> = fields
        .iter()
        .map(|field: &Int64Array| field.is_valid(row).then(|| field.value(row)))
        .collect();
    let (Some(&[year, month, day, hour, minute]), true) =
        (values.as_deref(), seconds.is_valid(row))
    else {
        return Ok(None);
    };
    timestamp_micros(TimestampFields {
        year,
        month,
        day,
        hour,
        minute,
        second: seconds.value(row),
    })
    .map(Some)
}

/// The microseconds since 1970 of `fields`, as PostgreSQL's `make_timestamp` makes it: seconds round to microseconds before they are checked, hour 24 and second 60 roll over, up to the end of the day, a negative year counts back from 1 BC, and no date comes before PostgreSQL's first, 24 November 4714 BC. Years from 262144 on, which PostgreSQL takes, are refused, beyond the calendar this counts in.
fn timestamp_micros(fields: TimestampFields) -> Result<i64, DataFusionError> {
    let TimestampFields {
        year,
        month,
        day,
        hour,
        minute,
        second,
    } = fields;
    let out_of_range = || {
        DataFusionError::Execution(format!(
            "date field value out of range: {year:04}-{month:02}-{day:02}"
        ))
    };
    let astronomical: i64 = if year < 0 { year + 1 } else { year };
    let (Ok(astronomical), Ok(month_number), Ok(day_number)) = (
        i32::try_from(astronomical),
        u32::try_from(month),
        u32::try_from(day),
    ) else {
        return Err(out_of_range());
    };
    let date: NaiveDate = NaiveDate::from_ymd_opt(astronomical, month_number, day_number)
        .filter(|_| year != 0)
        .ok_or_else(out_of_range)?;
    if date < FIRST_JULIAN_DAY {
        return Err(DataFusionError::Execution("date out of range".to_string()));
    }
    let time_out_of_range = || {
        DataFusionError::Execution(format!(
            "time field value out of range: {hour}:{minute:02}:{second}"
        ))
    };
    let micros: f64 = (second * MICROS_PER_SECOND as f64).round_ties_even();
    if !(0..=HOURS_PER_DAY).contains(&hour)
        || !(0..=MAX_MINUTE).contains(&minute)
        || !(0.0..=MAX_SECOND * MICROS_PER_SECOND as f64).contains(&micros)
    {
        return Err(time_out_of_range());
    }
    let time: i64 =
        (hour * MINUTES_PER_HOUR + minute) * SECONDS_PER_MINUTE * MICROS_PER_SECOND + micros as i64;
    if time > HOURS_PER_DAY * MINUTES_PER_HOUR * SECONDS_PER_MINUTE * MICROS_PER_SECOND {
        return Err(time_out_of_range());
    }
    Ok(date.and_time(NaiveTime::MIN).and_utc().timestamp_micros() + time)
}

/// `later` less `earlier` as PostgreSQL's `age` counts it: field by field, borrowing from the next field up, a day borrowed taking the length of the month of the earlier timestamp, or of the first when the answer is negative.
fn age(later: NaiveDateTime, earlier: NaiveDateTime) -> IntervalMonthDayNano {
    let negative: bool = later < earlier;
    let sign: i64 = if negative { -1 } else { 1 };
    let mut nanos: i64 = sign * (i64::from(later.nanosecond()) - i64::from(earlier.nanosecond()));
    let mut seconds: i64 = sign * (i64::from(later.second()) - i64::from(earlier.second()));
    let mut minutes: i64 = sign * (i64::from(later.minute()) - i64::from(earlier.minute()));
    let mut hours: i64 = sign * (i64::from(later.hour()) - i64::from(earlier.hour()));
    let mut days: i64 = sign * (i64::from(later.day()) - i64::from(earlier.day()));
    let mut months: i64 = sign * (i64::from(later.month()) - i64::from(earlier.month()));
    let mut years: i64 = sign * (i64::from(later.year()) - i64::from(earlier.year()));
    if nanos < 0 {
        nanos += NANOS_PER_SECOND;
        seconds -= 1;
    }
    if seconds < 0 {
        seconds += SECONDS_PER_MINUTE;
        minutes -= 1;
    }
    if minutes < 0 {
        minutes += MINUTES_PER_HOUR;
        hours -= 1;
    }
    if hours < 0 {
        hours += HOURS_PER_DAY;
        days -= 1;
    }
    let borrowed: NaiveDateTime = if negative { later } else { earlier };
    while days < 0 {
        days += month_length(borrowed.date());
        months -= 1;
    }
    while months < 0 {
        months += MONTHS_PER_YEAR;
        years -= 1;
    }
    let time: i64 = ((hours * MINUTES_PER_HOUR + minutes) * SECONDS_PER_MINUTE + seconds)
        * NANOS_PER_SECOND
        + nanos;
    IntervalMonthDayNano {
        months: i32::try_from(sign * (years * MONTHS_PER_YEAR + months)).unwrap_or(i32::MAX),
        days: i32::try_from(sign * days).unwrap_or(i32::MAX),
        nanoseconds: sign * time,
    }
}

/// The number of days in the month of `date`.
fn month_length(date: NaiveDate) -> i64 {
    let first: Option<NaiveDate> = date.with_day(1);
    let next: Option<NaiveDate> =
        first.and_then(|first: NaiveDate| first.checked_add_months(Months::new(1)));
    match (first, next) {
        (Some(first), Some(next)) => (next - first).num_days(),
        _ => i64::from(date.day()),
    }
}

/// `array` as timestamps in microseconds, PostgreSQL's precision, which reach years before 1677 and after 2262.
fn microsecond_stamps(array: &ArrayRef) -> Result<TimestampMicrosecondArray, DataFusionError> {
    let stamps: ArrayRef = cast(array, &DataType::Timestamp(TimeUnit::Microsecond, None))?;
    stamps
        .as_any()
        .downcast_ref::<TimestampMicrosecondArray>()
        .cloned()
        .ok_or_else(|| DataFusionError::Internal("age expects timestamps".to_string()))
}

/// `array` as 64-bit integers.
fn integers(array: &ArrayRef) -> Result<Int64Array, DataFusionError> {
    let integers: ArrayRef = cast(array, &DataType::Int64)?;
    integers
        .as_any()
        .downcast_ref::<Int64Array>()
        .cloned()
        .ok_or_else(|| DataFusionError::Internal("make_timestamp expects integers".to_string()))
}

/// The timestamp at `row` of `stamps`, none when it is NULL.
fn stamp(stamps: &TimestampMicrosecondArray, row: usize) -> Option<NaiveDateTime> {
    stamps
        .value_as_datetime(row)
        .filter(|_| stamps.is_valid(row))
}

/// Whether every one of `args` is a scalar.
fn all_scalar(args: &[ColumnarValue]) -> bool {
    args.iter()
        .all(|arg: &ColumnarValue| matches!(arg, ColumnarValue::Scalar(_)))
}

/// `answer`, a scalar when every argument was.
fn answered(answer: ArrayRef, scalar: bool) -> Result<ColumnarValue, DataFusionError> {
    Ok(if scalar {
        ColumnarValue::Scalar(ScalarValue::try_from_array(&answer, 0)?)
    } else {
        ColumnarValue::Array(answer)
    })
}
