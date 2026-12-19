//! The SQLBuild format's versions and names.

/// The `semantic_version` this release reads.
pub(crate) const SEMANTIC_VERSION: u64 = 1;

/// The field naming the format's version.
pub(crate) const VERSION_FIELD: &str = "semantic_version";

/// The item a diagnostic about the time spine names.
pub(crate) const TIME_SPINE_ITEM: &str = "time_spine";
