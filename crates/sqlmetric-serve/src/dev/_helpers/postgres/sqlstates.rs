//! `sqlstate`: the SQLSTATE and message PostgreSQL 17 refuses a statement with, for an error dev raises itself as a `PostgresError`, and for the errors DataFusion and arrow raise where PostgreSQL raises its own: a division by zero, text cast to an integer, a float or a date that is none, and a scalar subquery that gives more than one row.

use std::error::Error;

use datafusion::arrow::error::ArrowError;
use datafusion::error::DataFusionError;

use crate::dev::constants::{
    CARDINALITY_VIOLATION, CAST_TEXT_PREFIX, CAST_TEXT_SEPARATOR, CAST_TEXT_SUFFIX,
    DATE_ARROW_TYPE, DATE_SEPARATORS, DATETIME_FIELD_OVERFLOW, DIVISION_BY_ZERO,
    INTEGER_ARROW_TYPES, INVALID_DATETIME_FORMAT, INVALID_TEXT_REPRESENTATION,
    NUMERIC_VALUE_OUT_OF_RANGE, POSTGRES_CAST_TYPES, SCALAR_SUBQUERY_ROWS, SUBQUERY_ROWS_MESSAGE,
    TOO_MANY_SUBQUERY_ROWS,
};
use crate::dev::errors::PostgresError;

/// PostgreSQL's SQLSTATE and message for `cause`; none for an error PostgreSQL has no counterpart of, which pgwire reports as XX000.
pub(crate) fn sqlstate(cause: &(dyn Error + 'static)) -> Option<(&'static str, String)> {
    if let Some(refusal) = cause.downcast_ref::<PostgresError>() {
        return Some((refusal.code, refusal.message.clone()));
    }
    if let Some(arrow) = cause.downcast_ref::<ArrowError>() {
        return match arrow {
            ArrowError::DivideByZero => Some((DIVISION_BY_ZERO, "division by zero".to_owned())),
            ArrowError::CastError(message) => cast_refusal(message),
            _ => None,
        };
    }
    match cause.downcast_ref::<DataFusionError>() {
        Some(DataFusionError::Execution(message))
            if message == SCALAR_SUBQUERY_ROWS || message == TOO_MANY_SUBQUERY_ROWS =>
        {
            Some((CARDINALITY_VIOLATION, SUBQUERY_ROWS_MESSAGE.to_owned()))
        }
        _ => None,
    }
}

/// PostgreSQL's refusal of the cast arrow's `message` reports, `Cannot cast string '<text>' to value of <type> type`, when `<type>` is one PostgreSQL reads text as: 22003 for an integer's digits beyond its type's range, 22P02 for text that is no number, and for a date 22008 when the text is written as one, digits and separators only, as `2024-13-01` is, or 22007 when it is not.
fn cast_refusal(message: &str) -> Option<(&'static str, String)> {
    let (text, arrow_type) = message
        .strip_prefix(CAST_TEXT_PREFIX)?
        .strip_suffix(CAST_TEXT_SUFFIX)?
        .rsplit_once(CAST_TEXT_SEPARATOR)?;
    let (_, postgres_type) = POSTGRES_CAST_TYPES
        .iter()
        .find(|(arrow, _)| *arrow == arrow_type)?;
    let trimmed: &str = text.trim();
    let integer_digits: &str = trimmed.strip_prefix(['+', '-']).unwrap_or(trimmed);
    let integer: bool =
        !integer_digits.is_empty() && integer_digits.bytes().all(|byte: u8| byte.is_ascii_digit());
    if INTEGER_ARROW_TYPES.contains(&arrow_type) && integer {
        return Some((
            NUMERIC_VALUE_OUT_OF_RANGE,
            format!("value \"{text}\" is out of range for type {postgres_type}"),
        ));
    }
    if arrow_type != DATE_ARROW_TYPE {
        return Some((
            INVALID_TEXT_REPRESENTATION,
            format!("invalid input syntax for type {postgres_type}: \"{text}\""),
        ));
    }
    let written_as_date: bool = text.matches('-').count() >= DATE_SEPARATORS
        && text
            .trim()
            .bytes()
            .all(|byte: u8| byte.is_ascii_digit() || b"-:. ".contains(&byte));
    Some(match written_as_date {
        true => (
            DATETIME_FIELD_OVERFLOW,
            format!("date/time field value out of range: \"{text}\""),
        ),
        false => (
            INVALID_DATETIME_FORMAT,
            format!("invalid input syntax for type date: \"{text}\""),
        ),
    })
}
