//! The DuckDB target metric scans read, opened read-only only while scans run and versioned by its files.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use datafusion::arrow::array::RecordBatch;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::common::{DataFusionError, Result};
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::mpsc::error::SendError;

use crate::cache::errors::CacheError;
use crate::cache::main::cache_key::cache_key;
use crate::cache::main::cached_answer::cached_answer;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::pushdown::metric_scan_exec::rows;
use crate::dev::constants::SETTLE_TIME;

/// The target every metric scan reads, and the cache its answers go through, if any. Scans running at once share one read-only handle, which closes when the last of them ends, so a rebuild between queries is never blocked by the server and is seen by the next query.
#[derive(Debug)]
pub(crate) struct Warehouse {
    /// The DuckDB database file.
    pub(crate) path: PathBuf,
    /// The result cache, or `None` to answer every scan from the target.
    pub(crate) cache: Option<Arc<ResultCache>>,
    /// The handle scans running now share, if any is open.
    pub(crate) live: Mutex<Weak<Mutex<duckdb::Connection>>>,
    /// Where the result cache problems scans meet go, for the server to report; once the server has stopped, nobody is left to report to.
    pub(crate) problems: UnboundedSender<CacheError>,
}

impl Warehouse {
    /// The rows `sql` returns, typed as `schema`: from the cache when it holds them for the target's current data, else from the target. An answer is kept only when the data did not change during the read, settled before it, and `sql` reads no clock, randomness or session.
    pub(crate) fn answer(&self, sql: &str, schema: &SchemaRef) -> Result<RecordBatch> {
        let Some(cache) = &self.cache else {
            return self.read(sql, schema);
        };
        let (version, settled) = data_version(&self.path)?;
        let read = || -> Result<(RecordBatch, bool)> {
            let batch: RecordBatch = self.read(sql, schema)?;
            let unchanged: bool = data_version(&self.path)?.0 == version;
            Ok((
                batch,
                unchanged && settled && !sqlmetric::reads_volatile(sql),
            ))
        };
        let target: String = self.path.display().to_string();
        let columns: String = format!("{:?}", schema.fields());
        let key: String = cache_key(&[env!("CARGO_PKG_VERSION"), &target, &version, &columns, sql]);
        let (batch, problem) = cached_answer(cache, &key, schema, read)?;
        if let Some(problem) = problem {
            let (Ok(()) | Err(SendError(_))) = self.problems.send(problem);
        }
        Ok(batch)
    }

    /// The rows `sql` returns on the target, through the handle scans share. The last scan closes the handle while holding `live`, so a scan never opens a second handle while the first closes, whose close would release the file lock both rely on.
    fn read(&self, sql: &str, schema: &SchemaRef) -> Result<RecordBatch> {
        let live: Arc<Mutex<duckdb::Connection>> = self.live()?;
        let answer: Result<RecordBatch> = live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()
            .map_err(external)
            .and_then(|connection| rows(&connection, sql, schema));
        let closing = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        drop(live);
        drop(closing);
        answer
    }

    /// The handle scans running now share, opened when none is.
    fn live(&self) -> Result<Arc<Mutex<duckdb::Connection>>> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(open) = live.upgrade() {
            return Ok(open);
        }
        let open: Arc<Mutex<duckdb::Connection>> = Arc::new(Mutex::new(read_only(&self.path)?));
        *live = Arc::downgrade(&open);
        Ok(open)
    }
}

/// The target's data version, the identity, size and modification time of the database file and of its write-ahead log, and whether its last change is older than `SETTLE_TIME`, so a write within one tick of a coarse file clock cannot hide.
fn data_version(path: &Path) -> Result<(String, bool)> {
    let mut wal = path.as_os_str().to_owned();
    wal.push(".wal");
    let (file, file_modified) = file_version(path)?;
    let (log, log_modified) = match file_version(Path::new(&wal)) {
        Ok(version) => version,
        Err(DataFusionError::IoError(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            (String::new(), SystemTime::UNIX_EPOCH)
        }
        Err(error) => return Err(error),
    };
    let settled: bool = SystemTime::now()
        .duration_since(file_modified.max(log_modified))
        .is_ok_and(|age| age >= SETTLE_TIME);
    Ok((format!("{file}|{log}"), settled))
}

/// `path`'s identity, size and modification time, and that time.
fn file_version(path: &Path) -> Result<(String, SystemTime)> {
    let metadata = std::fs::metadata(path)?;
    let modified: SystemTime = metadata.modified()?;
    let since_epoch: Duration = modified
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default();
    Ok((
        format!(
            "{}:{}:{}",
            identity(&metadata),
            metadata.len(),
            since_epoch.as_nanos()
        ),
        modified,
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
    let config = duckdb::Config::default()
        .access_mode(duckdb::AccessMode::ReadOnly)
        .map_err(external)?;
    duckdb::Connection::open_with_flags(path, config).map_err(external)
}

/// A DuckDB error as DataFusion's.
fn external(error: duckdb::Error) -> DataFusionError {
    DataFusionError::External(Box::new(error))
}
