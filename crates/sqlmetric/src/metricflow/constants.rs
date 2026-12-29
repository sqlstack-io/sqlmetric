//! Values MetricFlow writes that the reader decides on.

/// The `period_agg` MetricFlow uses when a cumulative metric sets none.
pub(crate) const DEFAULT_PERIOD_AGG: &str = "first";

/// The template call naming a metric, such as `{{ Metric('revenue', group_by=['customer']) }}`.
pub(crate) const METRIC_CALL: &str = "Metric";

/// The method a saved query's `order_by` item calls to order largest first, as in `Metric('revenue').descending(True)`.
pub(crate) const DESCENDING_METHOD: &str = "descending";

/// Python's true, as a template call writes it.
pub(crate) const PYTHON_TRUE: &str = "True";

/// Python's false, as a template call writes it.
pub(crate) const PYTHON_FALSE: &str = "False";
