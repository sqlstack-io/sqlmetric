//! `sqlmetric_temporal_text`: a `timestamp`, `timestamp with time zone`, `time` or `interval` cast to text as PostgreSQL 17 writes it in the ISO `DateStyle` and the `postgres` `IntervalStyle`, where Arrow's cast writes `2026-12-23T07:00:01.500` and `1 days 2 hours`.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, AsArray, IntervalMonthDayNanoArray, PrimitiveArray, StringArray,
    Time64MicrosecondArray, TimestampMicrosecondArray,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{ArrowPrimitiveType, DataType, IntervalUnit, TimeUnit};
use datafusion::common::{DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::{
    ColumnarValue, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature, Volatility,
};

use chrono::Datelike;

use crate::dev::constants::{
    BEFORE_CHRIST, MICROS_PER_SECOND, MINUTES_PER_HOUR, MONTHS_PER_YEAR, NANOS_PER_MICRO,
    SECONDS_PER_MINUTE, TEMPORAL_TEXT, UTC_OFFSET_TEXT,
};

/// Whether a cast of `data_type` to text is written by `temporal_text`.
pub(crate) fn writes_temporal(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Timestamp(..) | DataType::Time32(_) | DataType::Time64(_) | DataType::Interval(_)
    )
}

/// `sqlmetric_temporal_text`.
pub(crate) fn temporal_text() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(TemporalText {
        signature: Signature::any(1, Volatility::Immutable),
    }))
}

/// Writes a `timestamp` as `2026-12-23 07:00:01.5`, a `timestamp with time zone`, which dev holds in UTC, with `+00` after it, a `time` as `07:00:01.5`, each fraction of a second without its trailing zeros, and an `interval` as `1 year 2 mons 3 days 04:05:06.5`.
#[derive(Debug, Hash, PartialEq, Eq)]
struct TemporalText {
    signature: Signature,
}

impl ScalarUDFImpl for TemporalText {
    fn name(&self) -> &str {
        TEMPORAL_TEXT
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = matches!(args.args[0], ColumnarValue::Scalar(_));
        let values: ArrayRef = ColumnarValue::values_to_arrays(&args.args)?.remove(0);
        let written: Vec<Option<String>> = match values.data_type() {
            DataType::Timestamp(_, zone) => {
                let micros: ArrayRef =
                    cast(&values, &DataType::Timestamp(TimeUnit::Microsecond, None))?;
                let micros: &TimestampMicrosecondArray = micros.as_primitive();
                let offset: &str = match zone {
                    Some(_) => UTC_OFFSET_TEXT,
                    None => "",
                };
                nullable(micros, |value: i64| timestamp_text(value, offset))
            }
            DataType::Time32(_) | DataType::Time64(_) => {
                let micros: ArrayRef = cast(&values, &DataType::Time64(TimeUnit::Microsecond))?;
                let micros: &Time64MicrosecondArray = micros.as_primitive();
                nullable(micros, time_text)
            }
            DataType::Interval(_) => {
                let parts: ArrayRef =
                    cast(&values, &DataType::Interval(IntervalUnit::MonthDayNano))?;
                let parts: &IntervalMonthDayNanoArray = parts.as_primitive();
                (0..parts.len())
                    .map(|row: usize| {
                        parts.is_valid(row).then(|| {
                            let value = parts.value(row);
                            interval_text(value.months, value.days, value.nanoseconds)
                        })
                    })
                    .collect()
            }
            other => {
                return Err(DataFusionError::Internal(format!(
                    "{TEMPORAL_TEXT} writes a timestamp, time or interval, not {other}"
                )));
            }
        };
        let written: ArrayRef = Arc::new(StringArray::from(written));
        Ok(match scalar {
            true => ColumnarValue::Scalar(ScalarValue::try_from_array(&written, 0)?),
            false => ColumnarValue::Array(written),
        })
    }
}

/// Each row of `values` written by `write`, NULL as NULL.
fn nullable<T: ArrowPrimitiveType<Native = i64>>(
    values: &PrimitiveArray<T>,
    write: impl Fn(i64) -> String,
) -> Vec<Option<String>> {
    values
        .iter()
        .map(|value: Option<i64>| value.map(&write))
        .collect()
}

/// `micros` since 1970 as `2026-12-23 07:00:01.5`, then `offset`; a year before 1 as PostgreSQL writes it, counted back from 1 BC with ` BC` after the offset, as `0044-03-15 12:00:00 BC`.
fn timestamp_text(micros: i64, offset: &str) -> String {
    let seconds: i64 = micros.div_euclid(MICROS_PER_SECOND);
    let fraction: i64 = micros.rem_euclid(MICROS_PER_SECOND);
    match chrono::DateTime::from_timestamp(seconds, 0) {
        Some(moment) => {
            let moment: chrono::NaiveDateTime = moment.naive_utc();
            let year: i32 = moment.year();
            let (shown, era): (i32, &str) = match year {
                ..=0 => (1 - year, BEFORE_CHRIST),
                _ => (year, ""),
            };
            format!(
                "{shown:04}-{}{}{offset}{era}",
                moment.format("%m-%d %H:%M:%S"),
                fraction_text(fraction)
            )
        }
        None => micros.to_string(),
    }
}

/// `micros` since midnight as `07:00:01.5`.
fn time_text(micros: i64) -> String {
    let seconds: i64 = micros.div_euclid(MICROS_PER_SECOND);
    format!(
        "{:02}:{:02}:{:02}{}",
        seconds / (MINUTES_PER_HOUR * SECONDS_PER_MINUTE),
        seconds / SECONDS_PER_MINUTE % MINUTES_PER_HOUR,
        seconds % SECONDS_PER_MINUTE,
        fraction_text(micros.rem_euclid(MICROS_PER_SECOND))
    )
}

/// An interval of `months`, `days` and `nanoseconds` as PostgreSQL's `postgres` style writes it: years, months and days each when not zero, with a plural unless exactly 1, then the time as `-04:05:06.5` when it is not zero or nothing else is written; once a part is negative, each later positive part is written with `+`, as `-1 days +02:00:00`.
fn interval_text(months: i32, days: i32, nanoseconds: i64) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut after_negative: bool = false;
    let years: i64 = i64::from(months) / MONTHS_PER_YEAR;
    let months: i64 = i64::from(months) % MONTHS_PER_YEAR;
    for (count, unit) in [(years, "year"), (months, "mon"), (i64::from(days), "day")] {
        if count != 0 {
            let plural: &str = if count == 1 { "" } else { "s" };
            let plus: &str = if after_negative && count > 0 { "+" } else { "" };
            parts.push(format!("{plus}{count} {unit}{plural}"));
            after_negative |= count < 0;
        }
    }
    let micros: i64 = nanoseconds / NANOS_PER_MICRO;
    if micros != 0 || parts.is_empty() {
        let sign: &str = match (micros < 0, after_negative) {
            (true, _) => "-",
            (false, true) => "+",
            (false, false) => "",
        };
        let micros: i64 = micros.abs();
        let seconds: i64 = micros / MICROS_PER_SECOND;
        let hours: i64 = seconds / (MINUTES_PER_HOUR * SECONDS_PER_MINUTE);
        parts.push(format!(
            "{sign}{hours:02}:{:02}:{:02}{}",
            seconds / SECONDS_PER_MINUTE % MINUTES_PER_HOUR,
            seconds % SECONDS_PER_MINUTE,
            fraction_text(micros % MICROS_PER_SECOND)
        ));
    }
    parts.join(" ")
}

/// A fraction of a second in microseconds as `.5`, without trailing zeros; nothing when it is zero.
fn fraction_text(micros: i64) -> String {
    match micros {
        0 => String::new(),
        _ => format!(".{micros:06}").trim_end_matches('0').to_owned(),
    }
}
