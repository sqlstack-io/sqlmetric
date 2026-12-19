//! The cases the resolution tests run.

use sqlmetric::resolve::models::DimensionTarget;

/// A dimension reference read from orders' metrics, and what it names, if anything.
pub(crate) struct DimensionTestCase {
    pub description: &'static str,
    pub reference: &'static str,
    pub expected_target: Option<DimensionTarget>,
}
