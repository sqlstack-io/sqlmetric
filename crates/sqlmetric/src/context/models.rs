//! Caller context values.

use serde::Serialize;

/// One caller context value, bound into a condition as a SQL literal of its type.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ContextValue {
    /// Text, bound as a quoted string.
    Text(String),
    /// A whole number.
    Integer(i64),
    /// A decimal number, by its digits, such as `-12.50`.
    Decimal(String),
    /// True or false.
    Boolean(bool),
}
