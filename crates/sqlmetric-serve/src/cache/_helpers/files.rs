//! Answer files: read when fresh, written through a unique temporary file and persisted, and evicted least recently read first.

use std::fs::File;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use datafusion::arrow::array::RecordBatch;
use datafusion::arrow::compute::concat_batches;
use datafusion::arrow::datatypes::SchemaRef;
use datafusion::parquet::arrow::ArrowWriter;
use datafusion::parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use datafusion::parquet::basic::{Compression, ZstdLevel};
use datafusion::parquet::file::metadata::{KeyValue, ParquetMetaData};
use datafusion::parquet::file::properties::WriterProperties;

use crate::cache::constants::{ANSWER_SUFFIX, KEY_DIGITS, WRITTEN_AT};
use crate::cache::errors::CacheError;

/// The answer in `path` when it exists, has `schema`'s columns and was written less than `ttl` ago; `None` when it is missing, stale or of other columns.
pub(crate) fn fresh_answer(
    path: &Path,
    schema: &SchemaRef,
    ttl: Option<Duration>,
) -> Result<Option<RecordBatch>, CacheError> {
    let file: File = match File::open(path) {
        Ok(file) => file,
        Err(source) if source.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_error(path, source)),
    };
    let builder =
        ParquetRecordBatchReaderBuilder::try_new(file).map_err(|source| CacheError::Parquet {
            path: path.to_path_buf(),
            source,
        })?;
    let fresh: bool = match written_at(builder.metadata()).map(str::parse::<u64>) {
        Some(Ok(written)) => ttl.is_none_or(|ttl| age(written) < ttl),
        Some(Err(_)) | None => false,
    };
    if !fresh || builder.schema().fields() != schema.fields() {
        return Ok(None);
    }
    let batches: Vec<RecordBatch> = builder
        .build()
        .map_err(|source| CacheError::Parquet {
            path: path.to_path_buf(),
            source,
        })?
        .collect::<Result<_, _>>()
        .map_err(|source| CacheError::Arrow {
            path: path.to_path_buf(),
            source,
        })?;
    concat_batches(schema, &batches)
        .map(Some)
        .map_err(|source| CacheError::Arrow {
            path: path.to_path_buf(),
            source,
        })
}

/// Writes `batch` to `path` as ZSTD Parquet, through a uniquely named temporary file in `dir`, so no reader or other writer sees a partial file.
pub(crate) fn write_answer(dir: &Path, path: &Path, batch: &RecordBatch) -> Result<(), CacheError> {
    let temporary = tempfile::Builder::new()
        .prefix(".sqlmetric-")
        .suffix(".tmp")
        .tempfile_in(dir)
        .map_err(|source| io_error(dir, source))?;
    let file: File = temporary
        .reopen()
        .map_err(|source| io_error(temporary.path(), source))?;
    write_parquet(path, file, batch)?;
    temporary
        .persist(path)
        .map_err(|error| io_error(path, error.error))?;
    Ok(())
}

/// Marks `path` as just read, so eviction keeps it longer.
pub(crate) fn touch(path: &Path) -> Result<(), CacheError> {
    File::options()
        .write(true)
        .open(path)
        .and_then(|file| file.set_modified(SystemTime::now()))
        .map_err(|source| io_error(path, source))
}

/// Removes the least recently read answers in `dir` until the rest hold at most `max_bytes`; an answer another process removed first is skipped, and no file but the cache's own answers is touched.
pub(crate) fn evict(dir: &Path, max_bytes: u64) -> Result<(), CacheError> {
    let mut answers: Vec<(SystemTime, u64, PathBuf)> = answer_files(dir)?;
    answers.sort();
    let mut total: u64 = answers.iter().map(|(_, size, _)| size).sum();
    for (_, size, path) in answers {
        if total <= max_bytes {
            break;
        }
        match std::fs::remove_file(&path) {
            Ok(()) => total = total.saturating_sub(size),
            Err(source) if source.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(io_error(&path, source)),
        }
    }
    Ok(())
}

/// `batch` as ZSTD Parquet into `file`, stamped with when it was written; `path` names the answer in errors.
fn write_parquet(path: &Path, file: File, batch: &RecordBatch) -> Result<(), CacheError> {
    let parquet_error = |source| CacheError::Parquet {
        path: path.to_path_buf(),
        source,
    };
    let properties: WriterProperties = WriterProperties::builder()
        .set_compression(Compression::ZSTD(ZstdLevel::default()))
        .set_key_value_metadata(Some(vec![KeyValue::new(
            WRITTEN_AT.to_owned(),
            now_millis().to_string(),
        )]))
        .build();
    let mut writer =
        ArrowWriter::try_new(file, batch.schema(), Some(properties)).map_err(parquet_error)?;
    writer.write(batch).map_err(parquet_error)?;
    writer.close().map_err(parquet_error)?;
    Ok(())
}

/// Each answer file in `dir` with when it was last read and its size; an answer removed meanwhile is left out.
fn answer_files(dir: &Path) -> Result<Vec<(SystemTime, u64, PathBuf)>, CacheError> {
    let mut answers: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in std::fs::read_dir(dir).map_err(|source| io_error(dir, source))? {
        let path: PathBuf = entry.map_err(|source| io_error(dir, source))?.path();
        if !is_answer(&path) {
            continue;
        }
        match std::fs::metadata(&path).and_then(|metadata| {
            metadata
                .modified()
                .map(|modified| (modified, metadata.len()))
        }) {
            Ok((modified, size)) => answers.push((modified, size, path)),
            Err(source) if source.kind() == ErrorKind::NotFound => {}
            Err(source) => return Err(io_error(&path, source)),
        }
    }
    Ok(answers)
}

/// Whether `path` names an answer the cache wrote: a key of hexadecimal digits followed by `ANSWER_SUFFIX`.
fn is_answer(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .and_then(|name| name.strip_suffix(ANSWER_SUFFIX))
        .is_some_and(|key| {
            key.len() == KEY_DIGITS && key.bytes().all(|byte| byte.is_ascii_hexdigit())
        })
}

/// The stamp of when the cache wrote the file `metadata` describes, in milliseconds since the Unix epoch, or `None` for a file it did not stamp.
fn written_at(metadata: &ParquetMetaData) -> Option<&str> {
    metadata
        .file_metadata()
        .key_value_metadata()?
        .iter()
        .find(|entry| entry.key == WRITTEN_AT)?
        .value
        .as_deref()
}

/// How long ago `written` was, in milliseconds since the Unix epoch.
fn age(written: u64) -> Duration {
    Duration::from_millis(now_millis().saturating_sub(written))
}

/// Milliseconds since the Unix epoch.
fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

/// A file system error on `path`.
fn io_error(path: &Path, source: std::io::Error) -> CacheError {
    CacheError::Io {
        path: path.to_path_buf(),
        source,
    }
}
