//! `value_text`: a value as PostgreSQL 17's output function for its type writes it.

use crate::values::main::numeric_text::numeric_text;
use crate::values::models::Value;

/// `value` as PostgreSQL writes it as text, none for NULL: a `boolean` as `t` or `f`, an integer in decimal, a `numeric` with its scale's places, text as it is. Floats are written as Rust's shortest text that reads back as them, which the caller formats as the session's `extra_float_digits` asks.
pub fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::Null => None,
        Value::Bool(true) => Some("t".to_owned()),
        Value::Bool(false) => Some("f".to_owned()),
        Value::Int2(value) => Some(value.to_string()),
        Value::Int4(value) => Some(value.to_string()),
        Value::Int8(value) => Some(value.to_string()),
        Value::Float4(value) => Some(value.to_string()),
        Value::Float8(value) => Some(value.to_string()),
        Value::Numeric(value) => Some(numeric_text(value)),
        Value::Text(value) => Some(value.clone()),
    }
}
