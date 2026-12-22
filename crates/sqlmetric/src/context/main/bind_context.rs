//! `bind_context`: a condition with its `@@CTX:key` placeholders bound to the caller's values.

use std::ops::Range;

use crate::context::_helpers::literals::literal;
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
