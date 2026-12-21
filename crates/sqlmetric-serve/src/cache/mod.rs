//! A bounded on-disk cache of metric scan answers, each an immutable ZSTD Parquet file. It holds no wire-protocol types, so any embedder can share it.

pub(crate) mod _helpers;
pub(crate) mod constants;
pub mod errors;
pub mod main;
pub mod models;
