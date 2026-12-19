//! Query planner constants.

/// The characters of a date such as `2025-01-31`, which a query's start or end time begins with.
pub(crate) const DATE_LENGTH: usize = 10;

/// The column of each row's metric time at the day, which cumulative windows compare.
pub(crate) const SPINE_DAY: &str = "__day";
