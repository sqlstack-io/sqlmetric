//! `value_from_text`: a value read from its text, as PostgreSQL 17's input function for its type reads it.

use crate::errors::EngineError;
use crate::values::_helpers::inputs::{bool_from_text, float_from_text, integer_from_text};
use crate::values::main::numeric_from_text::numeric_from_text;
use crate::values::models::{PgType, Value};

/// `text` read as a value of `pg_type`, refused with PostgreSQL's error when the type's input function refuses it; `Text` and `Unknown` take it as it is.
pub fn value_from_text(text: &str, pg_type: PgType) -> Result<Value, EngineError> {
    match pg_type {
        PgType::Bool => bool_from_text(text).map(Value::Bool),
        PgType::Int2 => integer_from_text(text, "smallint", i16::MIN.into(), i16::MAX.into())
            .map(|value| Value::Int2(i16::try_from(value).unwrap_or_default())),
        PgType::Int4 => integer_from_text(text, "integer", i32::MIN.into(), i32::MAX.into())
            .map(|value| Value::Int4(i32::try_from(value).unwrap_or_default())),
        PgType::Int8 => integer_from_text(text, "bigint", i64::MIN, i64::MAX).map(Value::Int8),
        PgType::Float4 => float_from_text(text, "real", |text| text.parse::<f32>().map(f64::from))
            .map(|value| Value::Float4(value as f32)),
        PgType::Float8 => {
            float_from_text(text, "double precision", |text| text.parse::<f64>()).map(Value::Float8)
        }
        PgType::Numeric => numeric_from_text(text).map(Value::Numeric),
        PgType::Text | PgType::Unknown => Ok(Value::Text(text.to_owned())),
    }
}
