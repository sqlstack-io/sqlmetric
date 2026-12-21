//! The result cache and its options.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Where a result cache keeps its answers, and for how long.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CacheOptions {
    /// The directory holding one Parquet file per answer.
    pub dir: PathBuf,
    /// The most bytes the directory holds; the least recently read answers are removed first.
    pub max_bytes: u64,
    /// How long an answer stays valid after it is written, or `None` to keep it until it is evicted.
    pub ttl: Option<Duration>,
}

/// Answers by key, kept as Parquet files under `options.dir`; callers asking for one key at once wait for a single computation.
#[derive(Debug)]
pub struct ResultCache {
    /// Where answers are kept, and for how long.
    pub options: CacheOptions,
    /// One lock per key being answered, so a key is computed once at a time.
    pub(crate) flights: Mutex<HashMap<String, Arc<Mutex<()>>>>,
}
