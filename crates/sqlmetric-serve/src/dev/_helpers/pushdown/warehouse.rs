//! The DuckDB target metric scans read, opened read-only only while scans run and versioned by its files.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::{Duration, SystemTime};

use duckdb::arrow::array::{
    ArrayRef, BooleanBuilder, Date32Builder, Decimal128Builder, Float32Builder, Float64Builder,
    Int8Builder, Int16Builder, Int32Builder, Int64Builder, RecordBatch, StringBuilder,
    TimestampMicrosecondBuilder, UInt8Builder, UInt16Builder, UInt32Builder, UInt64Builder,
};
use duckdb::arrow::datatypes::{DataType, SchemaRef, TimeUnit};
use duckdb::types::Value;
use sqlmetric::context::types::QueryContext;
use tokio::sync::mpsc::UnboundedSender;
use tokio::sync::mpsc::error::SendError;

use crate::cache::errors::CacheError;
use crate::cache::main::cache_key::cache_key;
use crate::cache::main::cached_answer::cached_answer;
use crate::cache::models::ResultCache;
use crate::dev::_helpers::views::arrow_types::arrow_type;
use crate::dev::constants::{CANCEL_POLL, SETTLE_TIME};

/// Why the warehouse cannot answer a metric scan, as one line.
type Result<T> = std::result::Result<T, String>;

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
    /// The rows `sql` returns, typed as `schema`, for a caller with `context`: from the cache when it holds them for the target's current data and that context, else from the target. An answer is kept only when the data did not change during the read, settled before it, and `sql` reads no clock, randomness or session.
    pub(crate) fn answer(
        &self,
        sql: &str,
        schema: &SchemaRef,
        context: &QueryContext,
        cancelled: &AtomicBool,
    ) -> Result<RecordBatch> {
        let Some(cache) = &self.cache else {
            return self.read(sql, schema, cancelled);
        };
        let (version, settled) = data_version(&self.path)?;
        let read = || -> Result<(RecordBatch, bool)> {
            let batch: RecordBatch = self.read(sql, schema, cancelled)?;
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
        Ok(batch)
    }

    /// The rows `sql` returns on the target, through the handle scans share. The last scan closes the handle while holding `live`, so a scan never opens a second handle while the first closes, whose close would release the file lock both rely on.
    fn read(&self, sql: &str, schema: &SchemaRef, cancelled: &AtomicBool) -> Result<RecordBatch> {
        let live: Arc<Mutex<duckdb::Connection>> = self.live()?;
        let answer: Result<RecordBatch> = live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .try_clone()
            .map_err(external)
            .and_then(|connection| interruptible_rows(&connection, sql, schema, cancelled));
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

/// `rows` on `connection`, interrupted once `cancelled` is set: a watcher checks the flag every `CANCEL_POLL` while DuckDB reads, and once it is set interrupts the connection's query at every check, since DuckDB clears an interrupt when its next statement starts, as PostgreSQL's cancel stops a scan; it ends as soon as the read does.
fn interruptible_rows(
    connection: &duckdb::Connection,
    sql: &str,
    schema: &SchemaRef,
    cancelled: &AtomicBool,
) -> Result<RecordBatch> {
    let interrupt = connection.interrupt_handle();
    let (finished, read_ends) = std::sync::mpsc::channel::<()>();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            while read_ends.recv_timeout(CANCEL_POLL) == Err(RecvTimeoutError::Timeout) {
                if cancelled.load(Ordering::Relaxed) {
                    interrupt.interrupt();
                }
            }
        });
        let answer: Result<RecordBatch> = rows(connection, sql, schema);
        drop(finished);
        answer
    })
}

/// The rows `sql` returns on `connection`, typed as `schema`; refused when the target's columns no longer have the types `schema` lists, as when the target was rebuilt with other types since dev started.
fn rows(connection: &duckdb::Connection, sql: &str, schema: &SchemaRef) -> Result<RecordBatch> {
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
    let mut rows = statement.query([]).map_err(external)?;
    let mut columns: Vec<Vec<Value>> = vec![Vec::new(); schema.fields().len()];
    while let Some(row) = rows.next().map_err(external)? {
        for (index, column) in columns.iter_mut().enumerate() {
            column.push(row.get(index).map_err(external)?);
        }
    }
    let arrays: Vec<ArrayRef> = columns
        .into_iter()
        .zip(schema.fields())
        .map(|(values, field)| column_array(values, field.data_type()))
        .collect::<Result<_>>()?;
    RecordBatch::try_new(Arc::clone(schema), arrays).map_err(|error| error.to_string())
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

/// `values`, one column of DuckDB's rows, as an array of `data_type`, the type the view lists the column at (`arrow_type`).
fn column_array(values: Vec<Value>, data_type: &DataType) -> Result<ArrayRef> {
    macro_rules! built {
        ($builder:expr, $($pattern:pat => $value:expr),+) => {{
            let mut builder = $builder;
            for value in values {
                match value {
                    Value::Null => builder.append_null(),
                    $($pattern => builder.append_value($value),)+
                    other => return Err(unsendable(&other)),
                }
            }
            Ok(Arc::new(builder.finish()) as ArrayRef)
        }};
    }
    match data_type {
        DataType::Boolean => built!(BooleanBuilder::new(), Value::Boolean(flag) => flag),
        DataType::Int8 => built!(Int8Builder::new(), Value::TinyInt(number) => number),
        DataType::Int16 => built!(Int16Builder::new(), Value::SmallInt(number) => number),
        DataType::Int32 => built!(Int32Builder::new(), Value::Int(number) => number),
        DataType::Int64 => built!(Int64Builder::new(), Value::BigInt(number) => number),
        DataType::UInt8 => built!(UInt8Builder::new(), Value::UTinyInt(number) => number),
        DataType::UInt16 => built!(UInt16Builder::new(), Value::USmallInt(number) => number),
        DataType::UInt32 => built!(UInt32Builder::new(), Value::UInt(number) => number),
        DataType::UInt64 => built!(UInt64Builder::new(), Value::UBigInt(number) => number),
        DataType::Float32 => built!(Float32Builder::new(), Value::Float(number) => number),
        DataType::Float64 => built!(Float64Builder::new(), Value::Double(number) => number),
        DataType::Decimal128(precision, scale) => {
            let mut builder = Decimal128Builder::new()
                .with_precision_and_scale(*precision, *scale)
                .map_err(|error| error.to_string())?;
            for value in values {
                match value {
                    Value::Null => builder.append_null(),
                    Value::HugeInt(number) if *scale == 0 => builder.append_value(number),
                    Value::Decimal(number) if i64::from(number.scale()) == i64::from(*scale) => {
                        builder.append_value(number.value());
                    }
                    other => return Err(unsendable(&other)),
                }
            }
            Ok(Arc::new(builder.finish()) as ArrayRef)
        }
        DataType::Date32 => built!(Date32Builder::new(), Value::Date32(days) => days),
        DataType::Timestamp(TimeUnit::Microsecond, zone) => built!(
            TimestampMicrosecondBuilder::new().with_timezone_opt(zone.clone()),
            Value::Timestamp(unit, instant) => match unit {
                duckdb::types::TimeUnit::Second => instant.saturating_mul(1_000_000),
                duckdb::types::TimeUnit::Millisecond => instant.saturating_mul(1_000),
                duckdb::types::TimeUnit::Microsecond => instant,
                duckdb::types::TimeUnit::Nanosecond => instant / 1_000,
            }
        ),
        DataType::Utf8 => {
            built!(StringBuilder::new(), Value::Text(text) | Value::Enum(text) => text)
        }
        other => Err(format!(
            "the warehouse returned a column of {other} sqlmetric dev cannot send"
        )),
    }
}

/// The error for a value DuckDB returned that its column's listed type cannot hold.
fn unsendable(value: &Value) -> String {
    format!("the warehouse returned a value sqlmetric dev cannot send: {value:?}")
}
