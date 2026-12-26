//! `value_from_text`: a value read from its text, as PostgreSQL 17's input function for its type reads it.

use crate::constants::INVALID_DATETIME_FORMAT;
use crate::errors::EngineError;
use crate::values::_helpers::temporal::temporal_text::input_name;
use crate::values::main::typed_from_text::typed_from_text;
use crate::values::models::{PgType, Session, Value};

/// `text` read as a value of `pg_type` in `session`, refused with PostgreSQL's error when the type's input function refuses it; `Text` and `Unknown` take it as it is. A date or time written in a form the engine does not read is refused as text of no date.
pub fn value_from_text(
    text: &str,
    pg_type: PgType,
    session: &Session,
) -> Result<Value, EngineError> {
    typed_from_text(text, pg_type, session).map_err(|failure| {
        failure.unwrap_or_else(|| {
            EngineError::new(
                INVALID_DATETIME_FORMAT,
                format!(
                    "invalid input syntax for type {}: \"{text}\"",
                    input_name(pg_type)
                ),
            )
        })
    })
}
