//! The cases the context tests run.

use sqlmetric::context::models::ContextValue;

/// A condition, the caller context, and the condition bound, or `error: ...`.
pub(crate) struct BindContextTestCase {
    pub description: &'static str,
    pub condition: &'static str,
    pub context: Vec<(&'static str, ContextValue)>,
    pub expected_bound: &'static str,
}
