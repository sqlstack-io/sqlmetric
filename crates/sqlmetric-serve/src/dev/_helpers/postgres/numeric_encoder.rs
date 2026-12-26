//! Dev's own encoder of a query's rows, and its own `numeric` encoder for the top-level `numeric` columns whose display scale differs from row to row, such as a division's or an `avg`'s. `numeric_display` writes each such value as its PostgreSQL text in a column marked `NUMERIC_METADATA`; this encoder describes the column as `numeric`, in RowDescription and in Describe, and writes each value in the format the client asked for: the text as it is, or PostgreSQL's binary `numeric`, with that row's display scale. arrow-pg writes every other value; a NULL interval, which it writes as `00:00:00`, is written as NULL, and a negative zero in a text float column, which pgwire writes as `0`, as PostgreSQL's `-0`.

use std::sync::Arc;

use arrow_pg::datatypes::{arrow_schema_to_pg_fields, encode_recordbatch};
use datafusion::arrow::array::{Array, ArrayRef, Float32Array, Float64Array};
use datafusion::arrow::datatypes::{DataType, Field, FieldRef, Schema};
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::common::DataFusionError;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::DataFrame;
use futures::StreamExt;
use pgwire::api::Type;
use pgwire::api::portal::Format;
use pgwire::api::results::{FieldFormat, FieldInfo, QueryResponse};
use pgwire::error::{PgWireError, PgWireResult};
use pgwire::messages::data::DataRow;
use pgwire::types::format::FormatOptions;

use sqlmetric_engine::numeric_binary;

use crate::dev::constants::{
    CHARACTER_TYPE_KEY, DEFAULT_FLOAT_DIGITS, DUPLICATE_ALIAS_PREFIX, LENGTH_BYTES, NEGATIVE_ZERO,
    NULL_LENGTH, NUMERIC_METADATA, VARIABLE_TYPE_SIZE,
};

/// DataFusion's `error`, as pgwire reports it.
fn api_error(error: DataFusionError) -> PgWireError {
    PgWireError::ApiError(Box::new(error))
}

/// The Postgres fields of `schema`'s columns in `format`, each column marked `NUMERIC_METADATA` and each `Decimal256`, which arrow-pg does not describe, described as `numeric`.
pub(crate) fn numeric_fields(schema: &Schema, format: &Format) -> PgWireResult<Vec<FieldInfo>> {
    let described: Schema = Schema::new_with_metadata(
        schema
            .fields()
            .iter()
            .map(|field: &FieldRef| match numeric(field) {
                true => Arc::new(Field::new(field.name(), DataType::Decimal128(1, 0), true)),
                false => Arc::clone(field),
            })
            .collect::<Vec<FieldRef>>(),
        schema.metadata().clone(),
    );
    Ok(arrow_schema_to_pg_fields(&described, format, None)?
        .into_iter()
        .zip(schema.fields().iter())
        .map(
            |(info, field): (FieldInfo, &FieldRef)| match numeric(field) {
                true => numeric_field(&info),
                false => character_field(info, field),
            },
        )
        .map(client_named)
        .collect())
}

/// `frame`'s rows as a Postgres response in `format`: its plan analyzed first, so its columns are described as its rows hold them, each batch written by arrow-pg, then each column marked `NUMERIC_METADATA` described as `numeric` and written as binary `numeric` where the client asked for binary, and each NULL interval written as NULL, which arrow-pg writes as `00:00:00`.
pub(crate) async fn encoded_frame(
    frame: DataFrame,
    format: &Format,
    options: Option<Arc<FormatOptions>>,
) -> PgWireResult<QueryResponse> {
    let (state, plan) = frame.into_parts();
    let plan: LogicalPlan = state.optimize(&plan).map_err(api_error)?;
    let schema: Schema = plan.schema().as_arrow().clone();
    let written: Arc<Vec<FieldInfo>> = Arc::new(
        arrow_schema_to_pg_fields(&schema, format, options)?
            .into_iter()
            .map(shortest_floats)
            .collect(),
    );
    let numeric: Vec<bool> = schema
        .fields()
        .iter()
        .map(|field: &FieldRef| field.metadata().contains_key(NUMERIC_METADATA))
        .collect();
    let described: Vec<FieldInfo> = written
        .iter()
        .zip(&numeric)
        .zip(schema.fields().iter())
        .map(
            |((info, marked), field): ((&FieldInfo, &bool), &FieldRef)| match marked {
                true => numeric_field(info),
                false => character_field(info.clone(), field),
            },
        )
        .map(client_named)
        .collect();
    let binary: Arc<Vec<bool>> = Arc::new(
        described
            .iter()
            .zip(&numeric)
            .map(|(info, marked): (&FieldInfo, &bool)| {
                *marked && info.format() == FieldFormat::Binary
            })
            .collect(),
    );
    let intervals: Arc<Vec<bool>> = Arc::new(
        schema
            .fields()
            .iter()
            .map(|field: &FieldRef| matches!(field.data_type(), DataType::Interval(_)))
            .collect(),
    );
    let floats: Arc<Vec<bool>> = Arc::new(
        written
            .iter()
            .map(|info: &FieldInfo| {
                info.format() == FieldFormat::Text
                    && matches!(*info.datatype(), Type::FLOAT4 | Type::FLOAT8)
            })
            .collect(),
    );
    let batches = DataFrame::new(state, plan)
        .execute_stream()
        .await
        .map_err(api_error)?;
    let rows = batches
        .map(move |batch: Result<RecordBatch, DataFusionError>| {
            futures::stream::iter(batch_rows(batch, &written, &binary, (&intervals, &floats)))
        })
        .flatten();
    Ok(QueryResponse::new(Arc::new(described), rows))
}

/// The rows of `batch` written in `written`'s fields, each rewritten as `encoded_row` rewrites it, its NULLs in the columns `intervals` marks written as NULL and its negative zeros in the text float columns `floats` marks written as `-0`; a failed batch is its error.
fn batch_rows(
    batch: Result<RecordBatch, DataFusionError>,
    written: &Arc<Vec<FieldInfo>>,
    binary: &[bool],
    (intervals, floats): (&[bool], &[bool]),
) -> Vec<PgWireResult<DataRow>> {
    let batch: RecordBatch = match batch {
        Ok(batch) => batch,
        Err(error) => return vec![Err(api_error(error))],
    };
    let nulls: Vec<Vec<bool>> = (0..batch.num_rows())
        .map(|row: usize| null_intervals(&batch, intervals, row))
        .collect();
    let zeros: Vec<Vec<bool>> = (0..batch.num_rows())
        .map(|row: usize| negative_zeros(&batch, floats, row))
        .collect();
    encode_recordbatch(Arc::clone(written), batch)
        .zip(nulls.into_iter().zip(zeros))
        .map(
            |(row, (nulls, zeros)): (PgWireResult<DataRow>, (Vec<bool>, Vec<bool>))| {
                encoded_row(row?, binary, &nulls, &zeros)
            },
        )
        .collect()
}

/// Which values of `batch`'s `row` are a negative zero in a column `floats` marks, which pgwire writes as `0` and PostgreSQL 17 as `-0`.
fn negative_zeros(batch: &RecordBatch, floats: &[bool], row: usize) -> Vec<bool> {
    let mut zeros: Vec<bool> = Vec::with_capacity(floats.len());
    for (float, column) in floats.iter().zip(batch.columns()) {
        let value: Option<f64> = match column.is_null(row) || !*float {
            true => None,
            false => match column.data_type() {
                DataType::Float64 => column
                    .as_any()
                    .downcast_ref::<Float64Array>()
                    .map(|values: &Float64Array| values.value(row)),
                DataType::Float32 => column
                    .as_any()
                    .downcast_ref::<Float32Array>()
                    .map(|values: &Float32Array| f64::from(values.value(row))),
                _ => None,
            },
        };
        zeros.push(matches!(value, Some(value) if value == 0.0 && value.is_sign_negative()));
    }
    zeros
}

/// Which values of `batch`'s `row` are NULL in a column `intervals` marks.
fn null_intervals(batch: &RecordBatch, intervals: &[bool], row: usize) -> Vec<bool> {
    intervals
        .iter()
        .zip(batch.columns())
        .map(|(interval, column): (&bool, &ArrayRef)| *interval && column.is_null(row))
        .collect()
}

/// `row` with each value `binary` marks rewritten from its text to binary `numeric`, each value `nulls` marks written as NULL, and each value `zeros` marks written as `-0`; refused when a marked value is no number.
pub(crate) fn encoded_row(
    mut row: DataRow,
    binary: &[bool],
    nulls: &[bool],
    zeros: &[bool],
) -> PgWireResult<DataRow> {
    if !binary.contains(&true) && !nulls.contains(&true) && !zeros.contains(&true) {
        return Ok(row);
    }
    let data: Vec<u8> = written_values(&row.data, binary, (nulls, zeros)).ok_or_else(|| {
        PgWireError::ApiError("dev wrote a numeric value it cannot read back as a number".into())
    })?;
    row.data.clear();
    row.data.extend_from_slice(&data);
    Ok(row)
}

/// Whether dev's encoder writes `field`: a column marked `NUMERIC_METADATA`, or a `Decimal256`.
fn numeric(field: &FieldRef) -> bool {
    field.metadata().contains_key(NUMERIC_METADATA)
        || matches!(field.data_type(), DataType::Decimal256(..))
}

/// `info` named as the client named its column: without `DUPLICATE_ALIAS_PREFIX`, which `sql_rewrites` names a column selected beside a wildcard that also selects one of its name with, since PostgreSQL answers two columns of one name and DataFusion refuses them.
fn client_named(info: FieldInfo) -> FieldInfo {
    let Some(name) = info.name().strip_prefix(DUPLICATE_ALIAS_PREFIX) else {
        return info;
    };
    FieldInfo::new(
        name.to_string(),
        info.table_id(),
        info.column_id(),
        info.datatype().clone(),
        info.format(),
    )
    .with_format_options(Arc::clone(info.format_options()))
    .with_type_size(info.type_size())
    .with_type_modifier(info.type_modifier())
}

/// `info`, a top-level `real` or `double precision` column, written in its shortest exact form whatever the client's `extra_float_digits`, so `postgres_text` rounds it once, from its exact value, as PostgreSQL does; pgwire rounds the floats inside an array or a row itself, for the client's setting.
fn shortest_floats(info: FieldInfo) -> FieldInfo {
    if !matches!(*info.datatype(), Type::FLOAT4 | Type::FLOAT8) {
        return info;
    }
    let mut options: FormatOptions = FormatOptions::clone(info.format_options());
    options.extra_float_digits = DEFAULT_FLOAT_DIGITS;
    FieldInfo::new(
        info.name().to_string(),
        info.table_id(),
        info.column_id(),
        info.datatype().clone(),
        info.format(),
    )
    .with_format_options(Arc::new(options))
    .with_type_size(info.type_size())
    .with_type_modifier(info.type_modifier())
}

/// `info`, of `field`, described as the `character` or `character varying` and type modifier `field` is marked `CHARACTER_TYPE_KEY` with, its values written as the text they are; any other `info` as it is.
fn character_field(info: FieldInfo, field: &FieldRef) -> FieldInfo {
    let Some((oid, typmod)) = field
        .metadata()
        .get(CHARACTER_TYPE_KEY)
        .and_then(|marked: &String| marked.split_once(':'))
    else {
        return info;
    };
    let (Ok(oid), Ok(typmod)) = (oid.parse::<u32>(), typmod.parse::<i32>()) else {
        return info;
    };
    let Some(datatype) = Type::from_oid(oid) else {
        return info;
    };
    FieldInfo::new(
        info.name().to_string(),
        info.table_id(),
        info.column_id(),
        datatype,
        info.format(),
    )
    .with_format_options(Arc::clone(info.format_options()))
    .with_type_size(VARIABLE_TYPE_SIZE)
    .with_type_modifier(typmod)
}

/// `info` described as an unconstrained `numeric`.
fn numeric_field(info: &FieldInfo) -> FieldInfo {
    FieldInfo::new(
        info.name().to_string(),
        info.table_id(),
        info.column_id(),
        Type::NUMERIC,
        info.format(),
    )
    .with_format_options(Arc::clone(info.format_options()))
    .with_type_size(VARIABLE_TYPE_SIZE)
}

/// The values of a row's `data`, each a length and its bytes, or a length of -1 for NULL, with each value `binary` marks rewritten from its text to binary `numeric`, each `nulls` marks written as NULL, and each `zeros` marks written as `-0`; none when `data` holds other than one value per column, or a marked value is no number.
fn written_values(
    data: &[u8],
    binary: &[bool],
    (nulls, zeros): (&[bool], &[bool]),
) -> Option<Vec<u8>> {
    let mut output: Vec<u8> = Vec::with_capacity(data.len());
    let mut rest: &[u8] = data;
    for (column, (rewrite, null)) in binary.iter().zip(nulls).enumerate() {
        let (length, after) = rest.split_first_chunk::<LENGTH_BYTES>()?;
        let length: i32 = i32::from_be_bytes(*length);
        let (value, after): (Option<&[u8]>, &[u8]) = match usize::try_from(length) {
            Ok(size) => {
                let (value, after) = after.split_at_checked(size)?;
                (Some(value), after)
            }
            Err(_) => (None, after),
        };
        rest = after;
        let value: Option<Vec<u8>> = match (value, rewrite, null) {
            (_, _, true) | (None, _, _) => None,
            (Some(_), false, false) if zeros.get(column) == Some(&true) => {
                Some(NEGATIVE_ZERO.to_vec())
            }
            (Some(value), true, false) => Some(numeric_binary(value)?),
            (Some(value), false, false) => Some(value.to_vec()),
        };
        match value {
            Some(value) => {
                output.extend_from_slice(&(value.len() as i32).to_be_bytes());
                output.extend_from_slice(&value);
            }
            None => output.extend_from_slice(&NULL_LENGTH.to_be_bytes()),
        }
    }
    rest.is_empty().then_some(output)
}

#[cfg(test)]
#[path = "../../../../tests/dev/test_numeric_encoder.rs"]
mod tests;
