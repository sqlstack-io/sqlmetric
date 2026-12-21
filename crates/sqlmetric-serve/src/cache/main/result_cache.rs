//! `result_cache`: a result cache keeping its answers in a directory.

use std::collections::HashMap;
use std::sync::Mutex;

use crate::cache::errors::CacheError;
use crate::cache::models::{CacheOptions, ResultCache};

/// A cache keeping its answers under `options.dir`, which is created when missing.
pub fn result_cache(options: CacheOptions) -> Result<ResultCache, CacheError> {
    std::fs::create_dir_all(&options.dir).map_err(|source| CacheError::Io {
        path: options.dir.clone(),
        source,
    })?;
    Ok(ResultCache {
        options,
        flights: Mutex::new(HashMap::new()),
    })
}
