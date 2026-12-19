//! What references resolve to.

use crate::ir::types::Granularity;

/// The definition a dimension reference names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DimensionTarget {
    /// A dimension or entity of a semantic model.
    Model {
        /// The model.
        model: String,
        /// The dimension or entity's name.
        name: String,
        /// The entities named on the way, for `customer__region`; empty for `customers.region`.
        entity_path: Vec<String>,
        /// The granularity a time dimension is read at, for `ordered_at__month`.
        granularity: Option<Granularity>,
    },
    /// `metric_time`: each metric's own time dimension.
    MetricTime {
        /// The granularity it is read at, for `metric_time__month`.
        granularity: Option<Granularity>,
    },
}
