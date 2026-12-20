//! Shared steps of the context tests.

use sqlmetric::context::models::ContextValue;
use sqlmetric::context::types::QueryContext;

/// `condition` bound in `context`, or `error: <why>`.
pub(crate) fn bound(condition: &str, context: &[(&str, ContextValue)]) -> String {
    let context: QueryContext = context
        .iter()
        .map(|(key, value)| ((*key).to_owned(), value.clone()))
        .collect();
    sqlmetric::bind_context(condition, &context).unwrap_or_else(|error| format!("error: {error}"))
}
