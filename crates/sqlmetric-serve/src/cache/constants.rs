//! Cache file names and metadata.

/// The Parquet metadata key holding when an answer was written, in milliseconds since the Unix epoch.
pub(crate) const WRITTEN_AT: &str = "sqlmetric.written_at_ms";

/// The end of a cached answer's file name, after its key; eviction touches no other file.
pub(crate) const ANSWER_SUFFIX: &str = ".sqlmetric.parquet";

/// How many hexadecimal digits a key has.
pub(crate) const KEY_DIGITS: usize = 64;

/// How many hold a key's lock when no caller waits on it: the cache's map and the caller finishing.
pub(crate) const IDLE_FLIGHT_HOLDERS: usize = 2;
