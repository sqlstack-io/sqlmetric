//! `typed_from_text`: a value read from its text, keeping a form the engine does not read apart from one PostgreSQL refuses.

use crate::errors::EngineError;
use crate::values::_helpers::temporal::temporal_text::{TextFailure, temporal_from_text};
use crate::values::_helpers::text::arrays::{array_from_text, vector_from_text};
use crate::values::_helpers::text::inputs::{
    bool_from_text, char_from_text, float_from_text, integer_from_text, name_from_text,
    oid_from_text,
};
use crate::values::main::numeric_from_text::numeric_from_text;
use crate::values::models::{PgType, Session, Value};

/// `text` read as a value of `pg_type` in `session`: PostgreSQL's refusal when the type's input function refuses it, none for a date or time in a form the engine does not read; `Text` and `Unknown` take it as it is.
pub(crate) fn typed_from_text(
    text: &str,
    pg_type: PgType,
    session: &Session,
) -> Result<Value, TextFailure> {
    let refused = |result: Result<Value, EngineError>| result.map_err(Some);
    match pg_type {
        PgType::Bool => refused(bool_from_text(text).map(Value::Bool)),
        PgType::Int2 => refused(
            integer_from_text(text, "smallint", i16::MIN.into(), i16::MAX.into())
                .map(|value| Value::Int2(i16::try_from(value).unwrap_or_default())),
        ),
        PgType::Int4 => refused(
            integer_from_text(text, "integer", i32::MIN.into(), i32::MAX.into())
                .map(|value| Value::Int4(i32::try_from(value).unwrap_or_default())),
        ),
        PgType::Int8 => {
            refused(integer_from_text(text, "bigint", i64::MIN, i64::MAX).map(Value::Int8))
        }
        PgType::Float4 => refused(
            float_from_text(text, "real", |text| text.parse::<f32>().map(f64::from))
                .map(|value| Value::Float4(value as f32)),
        ),
        PgType::Float8 => refused(
            float_from_text(text, "double precision", |text| text.parse::<f64>())
                .map(Value::Float8),
        ),
        PgType::Numeric => refused(numeric_from_text(text).map(Value::Numeric)),
        PgType::Text | PgType::Varchar | PgType::Bpchar | PgType::Unknown => {
            Ok(Value::Text(text.to_owned()))
        }
        PgType::Name => Ok(Value::Text(name_from_text(text))),
        PgType::Oid => refused(oid_from_text(text).map(Value::Oid)),
        PgType::Char => Ok(Value::Char(char_from_text(text))),
        PgType::Array(element) => {
            array_from_text(text, &|item| typed_from_text(item, *element, session))
                .map(|array| Value::Array(Box::new(array)))
        }
        PgType::Int2Vector | PgType::OidVector => {
            let element: PgType = pg_type.element_type().ok_or(None)?;
            vector_from_text(text, &|item| typed_from_text(item, element, session))
                .map(|array| Value::Array(Box::new(array)))
        }
        PgType::Catalog(_) | PgType::ExpandedArray(_) | PgType::Record | PgType::Json => Err(None),
        PgType::Date
        | PgType::Time
        | PgType::Timestamp
        | PgType::TimestampTz
        | PgType::Interval => temporal_from_text(text, pg_type, session),
    }
}
