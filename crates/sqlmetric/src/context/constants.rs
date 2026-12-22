//! The placeholder that reads the caller context, and the operators structured filters take.

use crate::context::types::FilterOp;

/// The namespace of `@@CTX:key`, which follows the `@@` token.
pub(crate) const CONTEXT_NAMESPACE: &str = "CTX";

/// Each filter operator by the name a filter writes it with.
pub(crate) const FILTER_OPS: [(&str, FilterOp); 11] = [
    ("=", FilterOp::Equal),
    ("!=", FilterOp::NotEqual),
    ("<", FilterOp::Less),
    ("<=", FilterOp::LessOrEqual),
    (">", FilterOp::Greater),
    (">=", FilterOp::GreaterOrEqual),
    ("in", FilterOp::In),
    ("not in", FilterOp::NotIn),
    ("between", FilterOp::Between),
    ("is null", FilterOp::IsNull),
    ("is not null", FilterOp::IsNotNull),
];
