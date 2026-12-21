//! The DuckDB target metric scans read, opened read-only for each scan and versioned by its files.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use datafusion::arrow::array::RecordBatch;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::common::{DataFusionError, Result};

use crate::cache::main::cache_key::cache_key;
use crate::cache::main::cached_answer::cached_answer;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::metric_scan_exec::rows;

/// The target every metric scan reads, and the cache its answers go through, if any. Each scan opens its own read-only connection, so a rebuild between queries is never blocked by the server and is seen by the next query.
#[derive(Debug)]
pub(crate) struct Warehouse {
    /// The DuckDB database file.
    pub(crate) path: PathBuf,
    /// The result cache, or `None` to answer every scan from the target.
    pub(crate) cache: Option<Arc<ResultCache>>,
}

impl Warehouse {
    /// The rows `sql` returns, typed as `schema`: from the cache when it holds them for the target's current data, else from the target, kept only when the data did not change during the read.
    pub(crate) fn answer(&self, sql: &str, schema: &SchemaRef) -> Result<RecordBatch> {
        let version: String = data_version(&self.path)?;
        let read = || -> Result<(RecordBatch, bool)> {
            let connection: duckdb::Connection = read_only(&self.path)?;
            let batch: RecordBatch = rows(&connection, sql, schema)?;
            drop(connection);
            Ok((batch, data_version(&self.path)? == version))
        };
        let Some(cache) = &self.cache else {
            return read().map(|(batch, _)| batch);
        };
        let target: String = self.path.display().to_string();
        let columns: String = format!("{:?}", schema.fields());
        let key: String = cache_key(&[env!("CARGO_PKG_VERSION"), &target, &version, &columns, sql]);
        cached_answer(cache, &key, schema, read)
    }
}

/// The target's data version: the identity, size and modification time of the database file and of its write-ahead log, which change whenever its data can.
fn data_version(path: &Path) -> Result<String> {
    let mut wal = path.as_os_str().to_owned();
    wal.push(".wal");
    Ok(format!(
        "{}|{}",
        file_version(path)?,
        file_version(Path::new(&wal)).unwrap_or_default()
    ))
}

/// `path`'s identity, size and modification time.
fn file_version(path: &Path) -> Result<String> {
    let metadata = std::fs::metadata(path)?;
    let modified = metadata
        .modified()?
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    Ok(format!(
        "{}:{}:{}",
        identity(&metadata),
        metadata.len(),
        modified.as_nanos()
    ))
}

/// The device and inode of a file, so a file replaced by another is a new version even with the same size and time.
#[cfg(unix)]
fn identity(metadata: &std::fs::Metadata) -> String {
    use std::os::unix::fs::MetadataExt;
    format!("{}.{}", metadata.dev(), metadata.ino())
}

/// No file identity off Unix; size and modification time still version the file.
#[cfg(not(unix))]
fn identity(_metadata: &std::fs::Metadata) -> String {
    String::new()
}

/// A read-only connection to the database at `path`.
fn read_only(path: &Path) -> Result<duckdb::Connection> {
    let external = |error: duckdb::Error| DataFusionError::External(Box::new(error));
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(external)?;
    duckdb::Connection::open_with_flags(path, config).map_err(external)
}
