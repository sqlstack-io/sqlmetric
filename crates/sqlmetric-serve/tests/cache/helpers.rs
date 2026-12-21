//! Caches, answers and cache contents the result cache tests share.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use datafusion::arrow::array::{
    ArrayRef, Date32Array, Decimal128Array, Float64Array, Int64Array, RecordBatch, StringArray,
    TimestampMicrosecondArray,
};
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

/// The keys whose answers `dir` keeps, in name order.
pub(crate) fn kept(dir: &Path) -> Vec<String> {
    let mut stems: Vec<String> = std::fs::read_dir(dir)
        .expect("read cache")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "parquet")
        })
        .filter_map(|path| {
            path.file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
        })
        .collect();
    stems.sort();
    stems
}

/// The size of one kept `answer`'s file.
pub(crate) fn answer_size() -> u64 {
    let dir = tempfile::tempdir().expect("cache directory");
    let cache: ResultCache = cache_in(dir.path(), u64::MAX, None);
    let batch: RecordBatch = answer(1);
    sqlmetric_serve::cache::main::cached_answer::cached_answer(
        &cache,
        "probe",
        &batch.schema(),
        || Ok((batch.clone(), true)),
    )
    .expect("answered");
    std::fs::metadata(dir.path().join("probe.parquet"))
        .expect("probe file")
        .len()
}
