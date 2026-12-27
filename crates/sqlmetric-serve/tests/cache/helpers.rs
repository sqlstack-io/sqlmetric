//! Caches, answers and cache contents the result cache tests share.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use duckdb::arrow::array::{
    ArrayRef, Date32Array, Decimal128Array, Float64Array, Int64Array, RecordBatch, StringArray,
    TimestampMicrosecondArray,
};
use sqlmetric_serve::cache::main::cache_key::cache_key;
use sqlmetric_serve::cache::main::cached_answer::cached_answer;
use sqlmetric_serve::cache::main::result_cache::result_cache;
use sqlmetric_serve::cache::models::{CacheOptions, ResultCache};

/// A cache in `dir` holding at most `max_bytes`, with `ttl`.
pub(crate) fn cache_in(dir: &Path, max_bytes: u64, ttl: Option<Duration>) -> ResultCache {
    result_cache(CacheOptions {
        dir: dir.to_path_buf(),
        max_bytes,
        ttl,
    })
    .expect("cache directory")
}

/// Two rows of every type a metric scan returns, with nulls, varying by `seed`.
pub(crate) fn answer(seed: i64) -> RecordBatch {
    let columns: Vec<(&str, ArrayRef)> = vec![
        ("count", Arc::new(Int64Array::from(vec![seed, -seed]))),
        ("share", Arc::new(Float64Array::from(vec![0.25, -1.5]))),
        (
            "amount",
            Arc::new(
                Decimal128Array::from(vec![Some(-987_i128), None])
                    .with_precision_and_scale(12, 2)
                    .expect("decimal type"),
            ),
        ),
        (
            "at",
            Arc::new(TimestampMicrosecondArray::from(vec![
                1_700_000_000_000_000,
                0,
            ])),
        ),
        ("day", Arc::new(Date32Array::from(vec![19_000, -1]))),
        (
            "channel",
            Arc::new(StringArray::from(vec![Some("web"), None])),
        ),
    ];
    RecordBatch::try_from_iter(columns).expect("answer")
}

/// The keys whose answers `dir` keeps, in key order.
pub(crate) fn kept(dir: &Path) -> Vec<String> {
    let mut keys: Vec<String> = std::fs::read_dir(dir)
        .expect("read cache")
        .filter_map(Result::ok)
        .filter_map(|entry| {
            entry
                .file_name()
                .to_str()
                .and_then(|name| name.strip_suffix(".sqlmetric.parquet"))
                .map(str::to_owned)
        })
        .collect();
    keys.sort();
    keys
}

/// The keys of `names`, in key order.
pub(crate) fn keys_of(names: &[&str]) -> Vec<String> {
    let mut keys: Vec<String> = names.iter().map(|name| cache_key(&[name])).collect();
    keys.sort();
    keys
}

/// Where `dir` keeps the answer named `name`.
pub(crate) fn answer_path(dir: &Path, name: &str) -> std::path::PathBuf {
    dir.join(format!("{}.sqlmetric.parquet", cache_key(&[name])))
}

/// The size of one kept `answer`'s file.
pub(crate) fn answer_size() -> u64 {
    let dir = tempfile::tempdir().expect("cache directory");
    let cache: ResultCache = cache_in(dir.path(), u64::MAX, None);
    let batch: RecordBatch = answer(1);
    cached_answer(&cache, &cache_key(&["probe"]), &batch.schema(), || {
        Ok::<_, String>((batch.clone(), true))
    })
    .expect("answered");
    std::fs::metadata(answer_path(dir.path(), "probe"))
        .expect("probe file")
        .len()
}
