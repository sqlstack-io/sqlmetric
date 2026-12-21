//! Why the result cache cannot read or keep an answer.

use std::path::PathBuf;

use datafusion::arrow::error::ArrowError;
use datafusion::parquet::errors::ParquetError;

/// Why the result cache cannot read or keep an answer; a missing answer is a miss, not an error.
#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    /// The file system refused a cache file.
    #[error("cache file {path}: {source}")]
    Io {
        /// The file.
        path: PathBuf,
        /// What the file system said.
        #[source]
        source: std::io::Error,
    },
    /// A cache file is not the Parquet the cache writes.
    #[error("cache file {path}: {source}")]
    Parquet {
        /// The file.
        path: PathBuf,
        /// What the Parquet reader or writer said.
        #[source]
        source: ParquetError,
    },
    /// A cached answer's columns could not be put together.
    #[error("cache file {path}: {source}")]
    Arrow {
        /// The file.
        path: PathBuf,
        /// What Arrow said.
        #[source]
        source: ArrowError,
    },
}
