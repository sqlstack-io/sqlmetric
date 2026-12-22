//! The caller context map.

use std::collections::BTreeMap;

use crate::context::models::ContextValue;

/// The caller context by key, such as a token's claims or `--context region=EMEA`.
pub type QueryContext = BTreeMap<String, ContextValue>;

/// How a structured filter compares its dimension with its values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterOp {
    /// `=`
    Equal,
    /// `!=`
    NotEqual,
    /// `<`
    Less,
    /// `<=`
    LessOrEqual,
    /// `>`
    Greater,
    /// `>=`
    GreaterOrEqual,
    /// `in`, one of the values.
    In,
    /// `not in`, none of the values.
    NotIn,
    /// `between`, from the first value to the second, both included.
    Between,
    /// `is null`
    IsNull,
    /// `is not null`
    IsNotNull,
}
