//! The metric pushdown: the rule that answers each aggregate over a view with one metric query, its scan and executor, and the warehouse it reads.

pub(crate) mod group_keys;
pub(crate) mod metric_scan;
pub(crate) mod metric_scan_exec;
pub(crate) mod pushdown_rule;
pub(crate) mod warehouse;
