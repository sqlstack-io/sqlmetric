//! Caller context values.

use serde::Serialize;

use crate::context::types::FilterOp;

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

/// A filter on one dimension, given as data rather than SQL, such as a caller's `country in ("GB", "FR")`: `filter_condition` writes it as a condition with its values as literals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryFilter {
    /// The dimension filtered, as queries reference it, such as `orders.country`.
    pub dimension: String,
    /// How the dimension compares with the values.
    pub op: FilterOp,
    /// The values compared with.
    pub values: Vec<ContextValue>,
}
