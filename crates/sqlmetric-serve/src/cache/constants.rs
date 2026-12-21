//! Cache file names and metadata.

/// The Parquet metadata key holding when an answer was written, in milliseconds since the Unix epoch.
pub(crate) const WRITTEN_AT: &str = "sqlmetric.written_at_ms";

/// The extension of a cached answer's file.
pub(crate) const ANSWER_EXTENSION: &str = "parquet";

/// How many hold a key's lock when no caller waits on it: the cache's map and the caller finishing.
pub(crate) const IDLE_FLIGHT_HOLDERS: usize = 2;
