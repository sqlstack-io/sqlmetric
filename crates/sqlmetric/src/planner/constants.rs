//! Query planner constants.

/// The characters of a date such as `2025-01-31`, which a query's start or end time begins with.
pub(crate) const DATE_LENGTH: usize = 10;

/// The column of each row's metric time at the day, which cumulative windows compare.
pub(crate) const SPINE_DAY: &str = "__day";

/// The column carrying a conversion row's value on the base row it is attributed to.
pub(crate) const CONVERSION_VALUE: &str = "__conversion_value";

/// The entity key a conversion joins base rows and conversion rows on.
pub(crate) const CONVERSION_ENTITY: &str = "__conversion_entity";

/// The time base rows and conversion rows are compared at, the coarser of their own granularities.
pub(crate) const CONVERSION_TIME: &str = "__conversion_time";

/// A base row's own time, which picks the latest of several base rows at one conversion time.
pub(crate) const CONVERSION_ORDER: &str = "__conversion_order";
