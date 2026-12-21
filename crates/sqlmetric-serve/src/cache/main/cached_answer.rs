//! `cached_answer`: an answer from the cache, or computed and kept.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use datafusion::arrow::array::RecordBatch;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::common::{DataFusionError, Result};

use crate::cache::_helpers::files::{evict, fresh_answer, touch, write_answer};
use crate::cache::_helpers::flights::{flight, land};
use crate::cache::constants::ANSWER_EXTENSION;
use crate::cache::errors::CacheError;
use crate::cache::models::ResultCache;

/// The answer `cache` keeps under `key` when it is there, fresh and has `schema`'s columns; otherwise `compute`'s, kept when `compute` says it may be. Callers asking for one key at once wait while the first computes, then read its answer. A cache file that cannot be read or written fails the answer.
pub fn cached_answer(
    cache: &ResultCache,
    key: &str,
    schema: &SchemaRef,
    compute: impl FnOnce() -> Result<(RecordBatch, bool)>,
) -> Result<RecordBatch> {
    let lock: Arc<Mutex<()>> = flight(cache, key);
    let answered: Result<RecordBatch> = {
        let _turn = lock.lock().unwrap_or_else(PoisonError::into_inner);
        answer_in_turn(cache, key, schema, compute)
    };
    land(cache, key, lock);
    answered
}

/// `cached_answer`'s work, once this caller holds the key's lock.
fn answer_in_turn(
    cache: &ResultCache,
    key: &str,
    schema: &SchemaRef,
    compute: impl FnOnce() -> Result<(RecordBatch, bool)>,
) -> Result<RecordBatch> {
    let external = |error: CacheError| DataFusionError::External(Box::new(error));
    let path: PathBuf = cache.options.dir.join(format!("{key}.{ANSWER_EXTENSION}"));
    if let Some(batch) = fresh_answer(&path, schema, cache.options.ttl).map_err(external)? {
        touch(&path).map_err(external)?;
        return Ok(batch);
    }
    let (batch, keep) = compute()?;
    if keep {
        write_answer(&path, &batch).map_err(external)?;
        evict(&cache.options.dir, cache.options.max_bytes).map_err(external)?;
    }
    Ok(batch)
}
