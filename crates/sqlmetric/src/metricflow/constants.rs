//! Values MetricFlow writes that the reader decides on.

/// The `period_agg` MetricFlow uses when a cumulative metric sets none.
pub(crate) const DEFAULT_PERIOD_AGG: &str = "first";
