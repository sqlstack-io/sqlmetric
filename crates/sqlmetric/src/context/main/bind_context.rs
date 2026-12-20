//! `bind_context`: a condition with its `@@CTX:key` placeholders bound to the caller's values.

use std::ops::Range;

use crate::context::_helpers::placeholders::placeholders;
use crate::context::errors::ContextError;
use crate::context::models::ContextValue;
use crate::context::types::QueryContext;

/// `condition` with each `@@CTX:key` replaced by its value as a parenthesised SQL literal; values are never read as SQL.
pub fn bind_context(condition: &str, context: &QueryContext) -> Result<String, ContextError> {
    let found: Vec<(Range<usize>, String)> = placeholders(condition)?;
    let mut bound: String = String::with_capacity(condition.len());
    let mut copied: usize = 0;
    for (range, key) in found {
        let value: &ContextValue = context.get(&key).ok_or(ContextError::Missing(key))?;
        bound.push_str(&condition[copied..range.start]);
        bound.push('(');
        bound.push_str(&literal(value)?);
        bound.push(')');
        copied = range.end;
    }
    bound.push_str(&condition[copied..]);
    Ok(bound)
}

/// A value as a SQL literal of its type; a decimal must be digits with an optional sign and point.
fn literal(value: &ContextValue) -> Result<String, ContextError> {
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

/// Whether `part` is one or more ASCII digits.
fn is_digits(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}
