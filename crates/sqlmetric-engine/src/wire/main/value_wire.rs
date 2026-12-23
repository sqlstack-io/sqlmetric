//! `value_wire`: a value as the bytes of a DataRow field, as PostgreSQL 17's output and send functions write it.

use crate::values::main::numeric_text::numeric_text;
use crate::values::main::value_text::value_text;
use crate::values::models::{Session, Value};
use crate::wire::_helpers::float_text::float_text;
use crate::wire::main::numeric_binary::numeric_binary;

/// `value` written in binary when `binary`, else as text for `settings`; none for NULL. A date is sent as its days, a time and timestamps as their microseconds, an interval as its microseconds, days and months.
pub fn value_wire(value: &Value, binary: bool, settings: &Session) -> Option<Vec<u8>> {
    match (value, binary) {
        (Value::Null, _) => None,
        (Value::Bool(value), true) => Some(vec![u8::from(*value)]),
        (Value::Bool(value), false) => Some(match value {
            true => b"t".to_vec(),
            false => b"f".to_vec(),
        }),
        (Value::Int2(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int4(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int8(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int2(value), false) => Some(value.to_string().into_bytes()),
        (Value::Int4(value), false) => Some(value.to_string().into_bytes()),
        (Value::Int8(value), false) => Some(value.to_string().into_bytes()),
        (Value::Float4(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Float8(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Float4(value), false) => {
            Some(float_text(f64::from(*value), true, settings.extra_float_digits).into_bytes())
        }
        (Value::Float8(value), false) => {
            Some(float_text(*value, false, settings.extra_float_digits).into_bytes())
        }
        (Value::Numeric(value), true) => numeric_binary(numeric_text(value).as_bytes()),
        (Value::Numeric(value), false) => Some(numeric_text(value).into_bytes()),
        (Value::Text(value), _) => Some(value.clone().into_bytes()),
        (Value::Date(days), true) => Some(days.to_be_bytes().to_vec()),
        (Value::Time(micros) | Value::Timestamp(micros) | Value::TimestampTz(micros), true) => {
            Some(micros.to_be_bytes().to_vec())
        }
        (Value::Interval(interval), true) => Some(
            [
                interval.micros.to_be_bytes().as_slice(),
                interval.days.to_be_bytes().as_slice(),
                interval.months.to_be_bytes().as_slice(),
            ]
            .concat(),
        ),
        (
            Value::Date(_)
            | Value::Time(_)
            | Value::Timestamp(_)
            | Value::TimestampTz(_)
            | Value::Interval(_),
            false,
        ) => value_text(value, settings).map(String::into_bytes),
    }
}
