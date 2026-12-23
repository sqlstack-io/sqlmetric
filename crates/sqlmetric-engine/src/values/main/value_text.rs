//! `value_text`: a value as PostgreSQL 17's output function for its type writes it.

use crate::values::_helpers::float_text::float_text;
use crate::values::_helpers::temporal_text::{
    clock_text, date_value_text, interval_value_text, timestamp_value_text,
};
use crate::values::_helpers::zones::utc_offset;
use crate::values::main::numeric_text::numeric_text;
use crate::values::models::{Session, Value};

/// `value` as PostgreSQL writes it as text in `session`, none for NULL: a `boolean` as `t` or `f`, an integer in decimal, a float as the session's `extra_float_digits` asks, a `numeric` with its scale's places, text as it is, dates and times in the ISO `DateStyle`, a `timestamptz` in the session's time zone, an interval in the `postgres` `IntervalStyle`.
pub fn value_text(value: &Value, session: &Session) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(true) => Some("t".to_owned()),
        Value::Bool(false) => Some("f".to_owned()),
        Value::Int2(value) => Some(value.to_string()),
        Value::Int4(value) => Some(value.to_string()),
        Value::Int8(value) => Some(value.to_string()),
        Value::Float4(value) => Some(float_text(
            f64::from(*value),
            true,
            session.extra_float_digits,
        )),
        Value::Float8(value) => Some(float_text(*value, false, session.extra_float_digits)),
        Value::Numeric(value) => Some(numeric_text(value)),
        Value::Text(value) => Some(value.clone()),
        Value::Date(days) => Some(date_value_text(*days)),
        Value::Time(micros) => Some(clock_text(*micros)),
        Value::Timestamp(micros) => Some(timestamp_value_text(*micros, None)),
        Value::TimestampTz(micros) => Some(timestamp_value_text(
            *micros,
            Some(
                session
                    .time_zone
                    .map_or(0, |zone| utc_offset(zone, *micros)),
            ),
        )),
        Value::Interval(interval) => Some(interval_value_text(interval)),
    }
}
