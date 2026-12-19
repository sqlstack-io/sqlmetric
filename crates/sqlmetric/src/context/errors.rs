//! Context binding errors.

/// Why a condition's context placeholders cannot be bound.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ContextError {
    /// The condition reads a key the caller context does not hold.
    #[error("the caller context has no \"{0}\"")]
    Missing(String),
    /// The condition or a context value cannot be read.
    #[error("{0}")]
    Invalid(String),
}
