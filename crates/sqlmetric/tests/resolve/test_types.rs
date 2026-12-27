//! The cases the resolution tests run.

use sqlmetric::resolve::models::DimensionTarget;

/// A dimension reference read from orders' metrics, and what it names, if anything.
pub(crate) struct DimensionTestCase {
    pub description: &'static str,
    pub reference: &'static str,
    pub expected_target: Option<DimensionTarget>,
}

/// A view of the shop project with one metric added to its model and to the view, and the metric its `COUNT(*)` reads or why it refuses.
pub(crate) struct RowCountTestCase {
    pub description: &'static str,
    pub view: &'static str,
    pub added: Option<AddedMetric>,
    pub expected_metric: Result<&'static str, &'static str>,
}

/// A base metric added to the shop project: its model, name, aggregation and expression.
pub(crate) struct AddedMetric {
    pub model: &'static str,
    pub name: &'static str,
    pub agg: sqlmetric::ir::types::Aggregation,
    pub expr: &'static str,
}
