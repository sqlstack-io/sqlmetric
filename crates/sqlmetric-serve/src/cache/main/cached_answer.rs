//! `cached_answer`: an answer from the cache, or computed and kept.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use duckdb::arrow::array::RecordBatch;
use duckdb::arrow::datatypes::SchemaRef;

use crate::cache::_helpers::files::{evict, fresh_answer, touch, write_answer};
use crate::cache::_helpers::flights::{flight, land};
use crate::cache::constants::ANSWER_SUFFIX;
use crate::cache::errors::CacheError;
use crate::cache::models::ResultCache;

/// The answer `cache` keeps under `key` when it is there, fresh and has `schema`'s columns; otherwise `compute`'s, kept when `compute` says it may be, or `compute`'s error. Callers asking for one key at once wait while the first computes, then read its answer. The cache never fails an answer: an unreadable answer file is computed again and replaced, and a file that cannot be marked, written or evicted comes back beside the answer as the problem to report.
pub fn cached_answer<E>(
    cache: &ResultCache,
    key: &str,
    schema: &SchemaRef,
    compute: impl FnOnce() -> Result<(RecordBatch, bool), E>,
) -> Result<(RecordBatch, Option<CacheError>), E> {
    let lock: Arc<Mutex<()>> = flight(cache, key);
    let answered = {
        let _turn = lock.lock().unwrap_or_else(PoisonError::into_inner);
        answer_in_turn(cache, key, schema, compute)
    };
    land(cache, key, lock);
    answered
}

/// `cached_answer`'s work, once this caller holds the key's lock.
fn answer_in_turn<E>(
    cache: &ResultCache,
    key: &str,
    schema: &SchemaRef,
    compute: impl FnOnce() -> Result<(RecordBatch, bool), E>,
) -> Result<(RecordBatch, Option<CacheError>), E> {
    let path: PathBuf = cache.options.dir.join(format!("{key}{ANSWER_SUFFIX}"));
    let unreadable: Option<CacheError> = match fresh_answer(&path, schema, cache.options.ttl) {
        Ok(Some(batch)) => return Ok((batch, touch(&path).err())),
        Ok(None) => None,
        Err(problem) => Some(problem),
    };
    let (batch, keep) = compute()?;
    if !keep {
        return Ok((batch, unreadable));
    }
    let kept: Option<CacheError> = write_answer(&cache.options.dir, &path, &batch)
        .and_then(|()| evict(&cache.options.dir, cache.options.max_bytes))
        .err();
    Ok((batch, kept.or(unreadable)))
}
