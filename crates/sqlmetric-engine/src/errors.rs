//! The errors the engine answers a statement with, as PostgreSQL reports them.

/// PostgreSQL's error for a statement: its SQLSTATE and its message.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct EngineError {
    pub code: &'static str,
    pub message: String,
}

impl EngineError {
    /// The error with SQLSTATE `code` and `message`.
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
