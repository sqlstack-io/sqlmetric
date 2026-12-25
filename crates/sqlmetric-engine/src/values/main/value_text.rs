//! `value_text`: a value as PostgreSQL 17's output function for its type writes it.

use crate::constants::HIGH_BIT_BYTE;
use crate::values::_helpers::temporal::temporal_text::{
    clock_text, date_value_text, interval_value_text, timestamp_value_text,
};
use crate::values::_helpers::temporal::zones::utc_offset;
use crate::values::_helpers::text::arrays::array_text;
use crate::values::_helpers::text::float_text::float_text;
use crate::values::_helpers::text::records::record_text;
use crate::values::main::numeric_text::numeric_text;
use crate::values::models::{Session, Value};

/// `value` as PostgreSQL writes it as text in `session`, none for NULL: a `boolean` as `t` or `f`, an integer in decimal, a float as the session's `extra_float_digits` asks, a `numeric` with its scale's places, text as it is, dates and times in the ISO `DateStyle`, a `timestamptz` in the session's time zone, an interval in the `postgres` `IntervalStyle`, an `oid` unsigned, a `"char"` as `charout` writes it, an array as `array_out` writes it.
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
        Value::Oid(oid) => Some(oid.to_string()),
        Value::Char(byte) => Some(char_text(*byte)),
        Value::Catalog(value) => Some(value.text.clone()),
        Value::Array(array) => Some(array_text(array, &|item| value_text(item, session))),
        Value::Record(fields) => Some(record_text(
            &fields
                .iter()
                .map(|field| value_text(field, session))
                .collect::<Vec<_>>(),
        )),
    }
}

/// A `"char"` as `charout` writes it: a byte with its high bit set as `\` and three octal digits, 0 as nothing, else the byte.
fn char_text(byte: u8) -> String {
    match byte {
        0 => String::new(),
        byte if byte >= HIGH_BIT_BYTE => format!("\\{byte:03o}"),
        byte => char::from(byte).to_string(),
    }
}
