//! `recorded_catalog`: PostgreSQL 17's catalog relations as `make pg-catalog-data` recorded them, read into Arrow batches typed as `pg_catalog` answers them. Each column takes the Arrow type of its PostgreSQL type: integers, floats and booleans their own, an oid or an oid alias such as `regproc` a 32-bit integer marked with its alias, so clients read it as that type, `"char"` text marked as `"char"`, `timestamp with time zone` a timestamp in UTC, `interval` an interval and `bytea` bytes. Every other type, such as an array, a vector or `pg_node_tree`, is held as the text PostgreSQL writes it.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use arrow_pg::datatypes::{PG_CHAR_KEY, PG_OID_ALIAS_KEY};
use datafusion::arrow::array::{
    ArrayRef, BinaryBuilder, BooleanBuilder, Float32Builder, Float64Builder, Int16Builder,
    Int32Builder, Int64Builder, IntervalMonthDayNanoBuilder, StringBuilder,
    TimestampMicrosecondBuilder,
};
use datafusion::arrow::datatypes::{
    DataType, Field, IntervalMonthDayNano, IntervalUnit, Schema, TimeUnit,
};
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::common::DataFusionError;

use crate::dev::constants::{
    MICROS_PER_SECOND, MINUTES_PER_HOUR, NANOS_PER_SECOND, NO_FUNCTION, OID_ALIASES, PG_CATALOG,
    RECORDED_CATALOG, SECONDS_PER_MINUTE, UTC,
};
use crate::dev::models::{RecordedColumns, RecordedRelation};

/// The recorded catalog, read once, as `recorded_catalog` reads it, each function's name as a `regproc` writes it, and the oids of the functions of each name.
static RECORDED: OnceLock<Arc<BTreeMap<String, RecordedRelation>>> = OnceLock::new();
static FUNCTION_NAMES: OnceLock<Arc<HashMap<i32, String>>> = OnceLock::new();
static FUNCTION_OIDS: OnceLock<Arc<HashMap<String, Vec<i32>>>> = OnceLock::new();

/// Every recorded relation, by its name, read once: the recorded catalog is built into dev, so every session shares it.
pub(crate) fn recorded_catalog() -> Result<Arc<BTreeMap<String, RecordedRelation>>, DataFusionError>
{
    if let Some(recorded) = RECORDED.get() {
        return Ok(Arc::clone(recorded));
    }
    let recorded: Arc<BTreeMap<String, RecordedRelation>> = Arc::new(read_catalog()?);
    Ok(Arc::clone(RECORDED.get_or_init(|| recorded)))
}

/// The text a `regproc` of `oid` writes, as PostgreSQL's does: its function's name, qualified with `pg_catalog` when other functions share the name, `-` for 0, and the number for an oid that is no recorded function.
pub(crate) fn function_name(oid: i32) -> String {
    if oid == 0 {
        return NO_FUNCTION.to_string();
    }
    let names: &Arc<HashMap<i32, String>> = FUNCTION_NAMES.get_or_init(|| {
        Arc::new(match recorded_catalog() {
            Ok(recorded) => function_names(&recorded),
            Err(_) => HashMap::new(),
        })
    });
    names.get(&oid).cloned().unwrap_or_else(|| oid.to_string())
}

/// The oids of the recorded functions named `name`, as a name cast to `regproc` finds them.
pub(crate) fn function_oids(name: &str) -> Vec<i32> {
    let oids: &Arc<HashMap<String, Vec<i32>>> = FUNCTION_OIDS.get_or_init(|| {
        let mut oids: HashMap<String, Vec<i32>> = HashMap::new();
        if let Ok(recorded) = recorded_catalog() {
            for (oid, function) in named_functions(&recorded) {
                oids.entry(function.to_string()).or_default().push(oid);
            }
        }
        Arc::new(oids)
    });
    oids.get(name).cloned().unwrap_or_default()
}

/// Each recorded function's name by its oid, qualified when it is overloaded.
fn function_names(recorded: &BTreeMap<String, RecordedRelation>) -> HashMap<i32, String> {
    let named: Vec<(i32, &str)> = named_functions(recorded);
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for (_, function) in &named {
        *uses.entry(function).or_default() += 1;
    }
    named
        .iter()
        .map(|(oid, function): &(i32, &str)| {
            let written: String = if uses.get(function).copied().unwrap_or(0) > 1 {
                format!("{PG_CATALOG}.{function}")
            } else {
                (*function).to_string()
            };
            (*oid, written)
        })
        .collect()
}

/// Each recorded function's oid and name.
fn named_functions(recorded: &BTreeMap<String, RecordedRelation>) -> Vec<(i32, &str)> {
    let Some(functions) = recorded.get("pg_proc") else {
        return Vec::new();
    };

    let at = |name: &str| {
        functions
            .columns
            .iter()
            .position(|(column, _)| column == name)
    };
    let (Some(oid), Some(name)) = (at("oid"), at("proname")) else {
        return Vec::new();
    };
    functions
        .rows
        .iter()
        .filter_map(|row: &Vec<Option<String>>| {
            let function: &str = row.get(name)?.as_deref()?;
            match integer(row.get(oid)?.as_deref()?) {
                Ok(oid) => Some((oid, function)),
                Err(_) => None,
            }
        })
        .collect()
}

/// Every recorded relation, by its name, read from the files built into dev.
fn read_catalog() -> Result<BTreeMap<String, RecordedRelation>, DataFusionError> {
    let mut relations: BTreeMap<String, RecordedRelation> = BTreeMap::new();
    for (name, recorded) in RECORDED_CATALOG {
        let mut lines = recorded.lines();
        let header: RecordedColumns = serde_json::from_str(lines.next().unwrap_or_default())
            .map_err(|error| unreadable(name, &error.to_string()))?;
        let rows: Vec<Vec<Option<String>>> = lines
            .map(serde_json::from_str::<Vec<Option<String>>>)
            .collect::<Result<_, _>>()
            .map_err(|error| unreadable(name, &error.to_string()))?;
        let batch: RecordBatch = typed_batch(&header.columns, &rows)
            .map_err(|error| unreadable(name, &error.to_string()))?;
        relations.insert(
            name.to_string(),
            RecordedRelation {
                columns: header.columns,
                rows,
                batch,
            },
        );
    }
    Ok(relations)
}

/// `rows`, each value the text PostgreSQL writes it as or NULL, as a batch of `columns`, each a name and a PostgreSQL type.
pub(crate) fn typed_batch(
    columns: &[(String, String)],
    rows: &[Vec<Option<String>>],
) -> Result<RecordBatch, DataFusionError> {
    let fields: Vec<Field> = columns
        .iter()
        .map(|(name, kind): &(String, String)| field(name, kind))
        .collect();
    let arrays: Vec<ArrayRef> = fields
        .iter()
        .enumerate()
        .map(|(index, field): (usize, &Field)| column(field, rows, index))
        .collect::<Result<_, _>>()?;
    Ok(RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays)?)
}

/// The field `pg_catalog` answers a column `name` of the PostgreSQL type `kind` with.
fn field(name: &str, kind: &str) -> Field {
    let marked = |key: &str, value: &str| HashMap::from([(key.to_string(), value.to_string())]);
    match kind {
        "boolean" => Field::new(name, DataType::Boolean, true),
        "smallint" => Field::new(name, DataType::Int16, true),
        "integer" | "xid" | "cid" => Field::new(name, DataType::Int32, true),
        "bigint" | "xid8" => Field::new(name, DataType::Int64, true),
        "real" => Field::new(name, DataType::Float32, true),
        "double precision" => Field::new(name, DataType::Float64, true),
        "timestamp with time zone" => Field::new(
            name,
            DataType::Timestamp(TimeUnit::Microsecond, Some(UTC.into())),
            true,
        ),
        "interval" => Field::new(name, DataType::Interval(IntervalUnit::MonthDayNano), true),
        "bytea" => Field::new(name, DataType::Binary, true),
        "\"char\"" => {
            Field::new(name, DataType::Utf8, true).with_metadata(marked(PG_CHAR_KEY, "char"))
        }
        alias if OID_ALIASES.contains(&alias) => {
            Field::new(name, DataType::Int32, true).with_metadata(marked(PG_OID_ALIAS_KEY, alias))
        }
        _ => Field::new(name, DataType::Utf8, true),
    }
}

/// The column at `index` of `rows`, typed as `field`.
fn column(
    field: &Field,
    rows: &[Vec<Option<String>>],
    index: usize,
) -> Result<ArrayRef, DataFusionError> {
    let values = rows
        .iter()
        .map(|row: &Vec<Option<String>>| row.get(index).and_then(Option::as_deref));
    Ok(match field.data_type() {
        DataType::Boolean => {
            let mut built: BooleanBuilder = BooleanBuilder::new();
            for value in values {
                built.append_option(value.map(read::<bool>).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Int16 => {
            let mut built: Int16Builder = Int16Builder::new();
            for value in values {
                built.append_option(value.map(read::<i16>).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Int32 => {
            let mut built: Int32Builder = Int32Builder::new();
            for value in values {
                built.append_option(value.map(integer).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Int64 => {
            let mut built: Int64Builder = Int64Builder::new();
            for value in values {
                built.append_option(value.map(read::<i64>).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Float32 => {
            let mut built: Float32Builder = Float32Builder::new();
            for value in values {
                built.append_option(value.map(read::<f32>).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Float64 => {
            let mut built: Float64Builder = Float64Builder::new();
            for value in values {
                built.append_option(value.map(read::<f64>).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Timestamp(_, _) => {
            let mut built = TimestampMicrosecondBuilder::new().with_timezone(UTC);
            for value in values {
                built.append_option(value.map(timestamp).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Interval(_) => {
            let mut built: IntervalMonthDayNanoBuilder = IntervalMonthDayNanoBuilder::new();
            for value in values {
                built.append_option(value.map(interval).transpose()?);
            }
            Arc::new(built.finish())
        }
        DataType::Binary => {
            let mut built: BinaryBuilder = BinaryBuilder::new();
            for value in values {
                built.append_option(value.map(bytes).transpose()?);
            }
            Arc::new(built.finish())
        }
        _ => {
            let mut built: StringBuilder = StringBuilder::new();
            for value in values {
                built.append_option(value);
            }
            Arc::new(built.finish())
        }
    })
}

/// `text` read as a `T`.
fn read<T: std::str::FromStr>(text: &str) -> Result<T, DataFusionError>
where
    T::Err: std::fmt::Display,
{
    text.parse::<T>()
        .map_err(|error| DataFusionError::Internal(format!("{text:?}: {error}")))
}

/// A 32-bit integer, or an oid, which counts to 2^32 and is held as the signed integer of its bits.
fn integer(text: &str) -> Result<i32, DataFusionError> {
    let wide: i64 = read::<i64>(text)?;
    match i32::try_from(wide) {
        Ok(value) => Ok(value),
        Err(_) => u32::try_from(wide)
            .map(u32::cast_signed)
            .map_err(|error| DataFusionError::Internal(format!("{text:?}: {error}"))),
    }
}

/// A `timestamp with time zone` as PostgreSQL writes it in UTC, such as `2024-01-01 00:00:00+00`, in microseconds since 1970.
fn timestamp(text: &str) -> Result<i64, DataFusionError> {
    chrono::DateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f%#z")
        .map(|time| time.timestamp_micros())
        .map_err(|error| DataFusionError::Internal(format!("{text:?}: {error}")))
}

/// An interval of hours, minutes and seconds as PostgreSQL writes it, such as `-03:30:00`, which is how the recorded catalog writes each of its intervals.
fn interval(text: &str) -> Result<IntervalMonthDayNano, DataFusionError> {
    let (negative, clock) = match text.strip_prefix('-') {
        Some(clock) => (true, clock),
        None => (false, text),
    };
    let parts: Vec<&str> = clock.split(':').collect();
    let [hours, minutes, seconds] = parts.as_slice() else {
        return Err(DataFusionError::Internal(format!(
            "{text:?} is not an interval of hours, minutes and seconds"
        )));
    };
    let whole: i64 = (read::<i64>(hours)? * MINUTES_PER_HOUR + read::<i64>(minutes)?)
        * SECONDS_PER_MINUTE
        * MICROS_PER_SECOND;
    let fraction: i64 = (read::<f64>(seconds)? * MICROS_PER_SECOND as f64).round() as i64;
    let nanoseconds: i64 = (whole + fraction) * (NANOS_PER_SECOND / MICROS_PER_SECOND);
    Ok(IntervalMonthDayNano::new(
        0,
        0,
        if negative { -nanoseconds } else { nanoseconds },
    ))
}

/// A `bytea` as PostgreSQL writes it in hex, such as `\x00ff`.
fn bytes(text: &str) -> Result<Vec<u8>, DataFusionError> {
    let hex: &str = text
        .strip_prefix("\\x")
        .ok_or_else(|| DataFusionError::Internal(format!("{text:?} is not hex bytea")))?;
    (0..hex.len())
        .step_by(2)
        .map(|start: usize| {
            hex.get(start..start + 2)
                .ok_or_else(|| DataFusionError::Internal(format!("{text:?} has an odd length")))
                .and_then(|pair: &str| {
                    u8::from_str_radix(pair, 16)
                        .map_err(|error| DataFusionError::Internal(format!("{text:?}: {error}")))
                })
        })
        .collect()
}

/// The error for a recorded relation `name` that cannot be read.
fn unreadable(name: &str, error: &str) -> DataFusionError {
    DataFusionError::Internal(format!(
        "the recorded pg_catalog.{name} cannot be read: {error}"
    ))
}
