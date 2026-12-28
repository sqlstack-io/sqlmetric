//! The DuckDB target metric scans read, opened read-only only while scans run and versioned by its files.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use duckdb::InterruptHandle;
use duckdb::arrow::array::{ArrayRef, RecordBatch, new_null_array};
use duckdb::arrow::compute::{cast, concat_batches};
use duckdb::arrow::datatypes::{DataType, SchemaRef, TimeUnit};
use sqlmetric::context::types::QueryContext;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::mpsc::error::SendError;

use crate::cache::errors::CacheError;
use crate::cache::main::cache_key::cache_key;
use crate::cache::main::cached_answer::cached_answer;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::views::arrow_types::arrow_type;
use crate::dev::constants::{CANCEL_POLL, SETTLE_TIME, STREAMED_BATCHES};

/// Why the warehouse cannot answer a metric scan, as one line.
type Result<T> = std::result::Result<T, String>;

/// The batches of rows a metric scan returns, in order; an error ends them.
pub(crate) type Batches<'a> = Box<dyn Iterator<Item = Result<RecordBatch>> + 'a>;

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
    /// The batches of rows `sql` returns, typed as `schema`, for a caller with `context`: from the cache when it holds them for the target's current data and that context, else read from the target, as one whole batch that is kept only when the data did not change during the read, settled before it, and `sql` reads no clock, randomness or session; without a cache, streamed as DuckDB computes them.
    pub(crate) fn answer<'a>(
        self: &Arc<Self>,
        sql: &str,
        schema: &SchemaRef,
        context: &QueryContext,
        cancelled: &'a AtomicBool,
    ) -> Result<Batches<'a>> {
        let Some(cache) = &self.cache else {
            return Ok(Box::new(self.read(sql, schema, cancelled)?));
        };
        let (version, settled) = data_version(&self.path)?;
        let read = || -> Result<(RecordBatch, bool)> {
            let batches: Vec<RecordBatch> =
                self.read(sql, schema, cancelled)?.collect::<Result<_>>()?;
            let batch: RecordBatch =
                concat_batches(schema, &batches).map_err(|error| error.to_string())?;
            let unchanged: bool = data_version(&self.path)?.0 == version;
            Ok((
                batch,
                unchanged && settled && !sqlmetric::reads_volatile(sql),
            ))
        };
        let target: String = self.path.display().to_string();
        let columns: String = format!("{:?}", schema.fields());
        let caller: String = format!("{context:?}");
        let key: String = cache_key(&[
            env!("CARGO_PKG_VERSION"),
            &target,
            &version,
            &columns,
            &caller,
            sql,
        ]);
        let (batch, problem) = cached_answer(cache, &key, schema, read)?;
        if let Some(problem) = problem {
            let (Ok(()) | Err(SendError(_))) = self.problems.send(problem);
        }
        Ok(Box::new(std::iter::once(Ok(batch))))
    }

    /// The batches of rows `sql` returns on the target, streamed from a read on its own thread through the handle scans share, at most `STREAMED_BATCHES` ahead of the caller. The last scan closes the handle while holding `live`, so a scan never opens a second handle while the first closes, whose close would release the file lock both rely on.
    fn read<'a>(
        self: &Arc<Self>,
        sql: &str,
        schema: &SchemaRef,
        cancelled: &'a AtomicBool,
    ) -> Result<StreamedBatches<'a>> {
        let live: Arc<Mutex<duckdb::Connection>> = self.live()?;
        let connection: duckdb::Connection = live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()
            .map_err(external)?;
        let interrupt: Arc<InterruptHandle> = connection.interrupt_handle();
        let (sender, batches) = sync_channel::<Result<Option<RecordBatch>>>(STREAMED_BATCHES);
        let warehouse: Arc<Warehouse> = Arc::clone(self);
        let (sql, schema): (String, SchemaRef) = (sql.to_owned(), Arc::clone(schema));
        std::thread::spawn(move || {
            let last: Result<Option<RecordBatch>> =
                match send_batches(&connection, &sql, &schema, &sender) {
                    Ok(()) => Ok(None),
                    Err(problem) => Err(problem),
                };
            let (Ok(()) | Err(std::sync::mpsc::SendError(_))) = sender.send(last);
            drop(connection);
            let closing = warehouse
                .live
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            drop(live);
            drop(closing);
        });
        Ok(StreamedBatches {
            batches,
            interrupt,
            cancelled,
            ended: false,
        })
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
    let (file, file_modified) = file_version(path).map_err(|error| error.to_string())?;
    let (log, log_modified) = match file_version(Path::new(&wal)) {
        Ok(version) => version,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (String::new(), SystemTime::UNIX_EPOCH)
        }
        Err(error) => return Err(error.to_string()),
    };
    let settled: bool = SystemTime::now()
        .duration_since(file_modified.max(log_modified))
        .is_ok_and(|age| age >= SETTLE_TIME);
    Ok((format!("{file}|{log}"), settled))
}

/// `path`'s identity, size and modification time, and that time.
fn file_version(path: &Path) -> std::io::Result<(String, SystemTime)> {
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

/// A DuckDB error as one line.
fn external(error: duckdb::Error) -> String {
    error.to_string()
}

/// Each batch of rows `sql` returns on `connection`, typed as `schema` (`listed`), sent through `sender` as DuckDB computes it, until the caller stops reading; refused when the target's columns no longer have the types `schema` lists, as when the target was rebuilt with other types since dev started.
fn send_batches(
    connection: &duckdb::Connection,
    sql: &str,
    schema: &SchemaRef,
    sender: &SyncSender<Result<Option<RecordBatch>>>,
) -> Result<()> {
    let described: Vec<(String, String)> = connection
        .prepare(&format!("DESCRIBE {sql}"))
        .and_then(|mut statement| {
            statement
                .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
                .and_then(Iterator::collect)
        })
        .map_err(external)?;
    if let Some(changed) = changed_column(&described, schema) {
        return Err(format!(
            "the target's column {changed} changed type since sqlmetric dev started; restart sqlmetric dev"
        ));
    }
    let mut statement = connection.prepare(sql).map_err(external)?;
    for batch in statement.stream_arrow([]).map_err(external)? {
        let batch: RecordBatch = listed(&batch.map_err(external)?, schema)?;
        match sender.send(Ok(Some(batch))) {
            Ok(()) => {}
            Err(std::sync::mpsc::SendError(_)) => return Ok(()),
        }
    }
    Ok(())
}

/// The batches of rows a warehouse read sends from its own thread, in order: once `cancelled` is set, the read's query is interrupted at every `CANCEL_POLL` the caller waits, since DuckDB clears an interrupt when its next statement starts, as PostgreSQL's cancel stops a scan; dropping them interrupts it too, so a read the caller stops early computes no more.
pub(crate) struct StreamedBatches<'a> {
    batches: Receiver<Result<Option<RecordBatch>>>,
    interrupt: Arc<InterruptHandle>,
    cancelled: &'a AtomicBool,
    /// Whether the read sent its last batch or its error.
    ended: bool,
}

impl Iterator for StreamedBatches<'_> {
    type Item = Result<RecordBatch>;

    fn next(&mut self) -> Option<Self::Item> {
        while !self.ended {
            match self.batches.recv_timeout(CANCEL_POLL) {
                Ok(Ok(Some(batch))) => return Some(Ok(batch)),
                Ok(Ok(None)) => self.ended = true,
                Ok(Err(problem)) => {
                    self.ended = true;
                    return Some(Err(problem));
                }
                Err(RecvTimeoutError::Timeout) => {
                    if self.cancelled.load(Ordering::Relaxed) {
                        self.interrupt.interrupt();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    self.ended = true;
                    return Some(Err(
                        "the warehouse read stopped before its last row".to_owned()
                    ));
                }
            }
        }
        None
    }
}

impl Drop for StreamedBatches<'_> {
    fn drop(&mut self) {
        self.interrupt.interrupt();
    }
}

/// `batch`, as DuckDB returned it, with the columns `schema` lists at the types it lists them at: a column of that type as it is, a column of DuckDB's `NULL` type as NULLs of it, an `ENUM`'s dictionary as its text, and a timestamp with a time zone read in microseconds whatever zone DuckDB names; refused for any other type, which the column's listed type cannot hold.
fn listed(batch: &RecordBatch, schema: &SchemaRef) -> Result<RecordBatch> {
    let columns: Vec<ArrayRef> = batch
        .columns()
        .iter()
        .zip(schema.fields())
        .map(
            |(column, field)| match (column.data_type(), field.data_type()) {
                (from, to) if from == to => Ok(Arc::clone(column)),
                (DataType::Null, to) => Ok(new_null_array(to, batch.num_rows())),
                (DataType::Dictionary(_, values), DataType::Utf8) if **values == DataType::Utf8 => {
                    cast(column, &DataType::Utf8).map_err(|error| error.to_string())
                }
                (
                    DataType::Timestamp(TimeUnit::Microsecond, Some(_)),
                    DataType::Timestamp(TimeUnit::Microsecond, Some(_)),
                ) => cast(column, field.data_type()).map_err(|error| error.to_string()),
                (other, _) => Err(format!(
                    "the warehouse returned a column of {other} sqlmetric dev cannot send"
                )),
            },
        )
        .collect::<Result<_>>()?;
    RecordBatch::try_new(Arc::clone(schema), columns).map_err(|error| error.to_string())
}

/// The first column `described`, DuckDB's description of a scan's rows as names and types, types differently from `schema`, which holds the types listed when the server started.
fn changed_column(described: &[(String, String)], schema: &SchemaRef) -> Option<String> {
    schema
        .fields()
        .iter()
        .zip(described)
        .find(|(field, (_, type_name))| &arrow_type(type_name) != field.data_type())
        .map(|(field, _)| format!("\"{}\"", field.name()))
}
