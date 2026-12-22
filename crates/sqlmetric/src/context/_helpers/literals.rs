//! Caller values as SQL literals of their type, never read as SQL.

use crate::context::errors::ContextError;
use crate::context::models::ContextValue;

/// A value as a SQL literal of its type; a decimal must be digits with an optional sign and point.
pub(crate) fn literal(value: &ContextValue) -> Result<String, ContextError> {
    match value {
        ContextValue::Text(text) if text.contains('\0') => Err(ContextError::Invalid(
            "a context value holds a NUL character, which SQL text cannot".to_owned(),
        )),
        ContextValue::Text(text) => Ok(format!("'{}'", text.replace('\'', "''"))),
        ContextValue::Integer(number) => Ok(number.to_string()),
        ContextValue::Decimal(digits) => {
            let unsigned: &str = digits.strip_prefix('-').unwrap_or(digits);
            let mut parts = unsigned.splitn(2, '.');
            let whole: bool = parts.all(is_digits);
            if whole {
                Ok(digits.clone())
            } else {
                Err(ContextError::Invalid(format!(
                    "context value \"{digits}\" is not a decimal number"
                )))
            }
        }
        ContextValue::Boolean(flag) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_owned()),
    }
}

/// A value as a parenthesized SQL literal of its type, as a structured filter compares with it.
pub(crate) fn parenthesized_literal(value: &ContextValue) -> Result<String, ContextError> {
    literal(value).map(|literal: String| format!("({literal})"))
}

/// Whether `part` is one or more ASCII digits.
fn is_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}
