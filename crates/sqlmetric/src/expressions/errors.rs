//! Expression errors.

/// An expression that is not valid SQL.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct ExpressionError {
    /// The parser's description of the problem.
    pub message: String,
}
