//! `context_free`: a condition with its `@@CTX:key` placeholders read as NULL, to check what it names.

use std::ops::Range;

use crate::context::_helpers::placeholders::placeholders;
use crate::context::errors::ContextError;

/// `condition` with each `@@CTX:key` replaced by `(NULL)`, so it parses without a caller context.
pub fn context_free(condition: &str) -> Result<String, ContextError> {
    let found: Vec<(Range<usize>, String)> = placeholders(condition)?;
    let mut free: String = String::with_capacity(condition.len());
    let mut copied: usize = 0;
    for (range, _) in found {
        free.push_str(&condition[copied..range.start]);
        free.push_str("(NULL)");
        copied = range.end;
    }
    free.push_str(&condition[copied..]);
    Ok(free)
}
