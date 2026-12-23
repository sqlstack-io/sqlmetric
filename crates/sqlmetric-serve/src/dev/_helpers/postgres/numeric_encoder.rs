//! Dev's own encoder of a query's rows, and its own `numeric` encoder for the top-level `numeric` columns whose display scale differs from row to row, such as a division's or an `avg`'s. `numeric_display` writes each such value as its PostgreSQL text in a column marked `NUMERIC_METADATA`; this encoder describes the column as `numeric`, in RowDescription and in Describe, and writes each value in the format the client asked for: the text as it is, or PostgreSQL's binary `numeric`, with that row's display scale. arrow-pg writes every other value; a NULL interval, which it writes as `00:00:00`, is written as NULL.

use std::sync::Arc;

use arrow_pg::datatypes::{arrow_schema_to_pg_fields, encode_recordbatch};
use datafusion::arrow::array::{Array, ArrayRef};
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

use crate::dev::constants::{
    DECIMAL_DIGITS_PER_GROUP, DUPLICATE_ALIAS_PREFIX, LENGTH_BYTES, NULL_LENGTH,
    NUMERIC_HEADER_BYTES, NUMERIC_METADATA, NUMERIC_NEGATIVE, NUMERIC_POSITIVE,
    NUMERIC_SPECIAL_SIGNS, TYPMOD_METADATA, VARIABLE_TYPE_SIZE,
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
                true => with_typmod(numeric_field(&info), field),
                false => with_typmod(info, field),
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
    let batches = DataFrame::new(state, plan)
        .execute_stream()
        .await
        .map_err(api_error)?;
    encoded_batches(&schema, batches, format, options)
}

/// `batches`, rows of `schema`, as a Postgres response in `format`, written as `encoded_frame` writes a query's rows; a column whose metadata holds `TYPMOD_METADATA` is described with that type modifier.
pub(crate) fn encoded_batches(
    schema: &Schema,
    batches: impl futures::Stream<Item = Result<RecordBatch, DataFusionError>> + Send + 'static,
    format: &Format,
    options: Option<Arc<FormatOptions>>,
) -> PgWireResult<QueryResponse> {
    let written: Arc<Vec<FieldInfo>> =
        Arc::new(arrow_schema_to_pg_fields(&schema, format, options)?);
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
            |((info, marked), field): ((&FieldInfo, &bool), &FieldRef)| {
                let info: FieldInfo = match marked {
                    true => numeric_field(info),
                    false => info.clone(),
                };
                with_typmod(info, field)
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
    let rows = batches
        .map(move |batch: Result<RecordBatch, DataFusionError>| {
            futures::stream::iter(batch_rows(batch, &written, &binary, &intervals))
        })
        .flatten();
    Ok(QueryResponse::new(Arc::new(described), rows))
}

/// The rows of `batch` written in `written`'s fields, each rewritten as `encoded_row` rewrites it, its NULLs in the columns `intervals` marks written as NULL; a failed batch is its error.
fn batch_rows(
    batch: Result<RecordBatch, DataFusionError>,
    written: &Arc<Vec<FieldInfo>>,
    binary: &[bool],
    intervals: &[bool],
) -> Vec<PgWireResult<DataRow>> {
    let batch: RecordBatch = match batch {
        Ok(batch) => batch,
        Err(error) => return vec![Err(api_error(error))],
    };
    let nulls: Vec<Vec<bool>> = (0..batch.num_rows())
        .map(|row: usize| null_intervals(&batch, intervals, row))
        .collect();
    encode_recordbatch(Arc::clone(written), batch)
        .zip(nulls)
        .map(|(row, nulls): (PgWireResult<DataRow>, Vec<bool>)| encoded_row(row?, binary, &nulls))
        .collect()
}

/// Which values of `batch`'s `row` are NULL in a column `intervals` marks.
fn null_intervals(batch: &RecordBatch, intervals: &[bool], row: usize) -> Vec<bool> {
    intervals
        .iter()
        .zip(batch.columns())
        .map(|(interval, column): (&bool, &ArrayRef)| *interval && column.is_null(row))
        .collect()
}

/// `row` with each value `binary` marks rewritten from its text to binary `numeric`, and each value `nulls` marks written as NULL; refused when a marked value is no number.
pub(crate) fn encoded_row(
    mut row: DataRow,
    binary: &[bool],
    nulls: &[bool],
) -> PgWireResult<DataRow> {
    if !binary.contains(&true) && !nulls.contains(&true) {
        return Ok(row);
    }
    let data: Vec<u8> = written_values(&row.data, binary, nulls).ok_or_else(|| {
        PgWireError::ApiError("dev wrote a numeric value it cannot read back as a number".into())
    })?;
    row.data.clear();
    row.data.extend_from_slice(&data);
    Ok(row)
}

/// `text`, a `numeric` as PostgreSQL writes it, such as `-12.50`, as PostgreSQL's binary `numeric`: its count of base-10000 digits, the weight of the first, its sign, its display scale, and the digits, or none for `NaN`, `Infinity` and `-Infinity` beside their sign words; none when `text` is no such number. A `numeric` dev writes has at most a few dozen digits, so each count fits its 16 bits.
pub(crate) fn numeric_binary(text: &[u8]) -> Option<Vec<u8>> {
    if let Some((_, sign)) = NUMERIC_SPECIAL_SIGNS.iter().find(|(name, _)| *name == text) {
        return Some(
            [0u16, 0, *sign, 0]
                .iter()
                .flat_map(|word| word.to_be_bytes())
                .collect(),
        );
    }
    let (negative, unsigned): (bool, &[u8]) = match text.split_first() {
        Some((b'-', unsigned)) => (true, unsigned),
        _ => (false, text),
    };
    let mut halves = unsigned.splitn(2, |byte: &u8| *byte == b'.');
    let whole: &[u8] = halves.next().unwrap_or_default();
    let fraction: &[u8] = halves.next().unwrap_or_default();
    if whole.is_empty() || !whole.iter().chain(fraction).all(u8::is_ascii_digit) {
        return None;
    }
    let group: usize = DECIMAL_DIGITS_PER_GROUP as usize;
    let leading_zeros: usize = whole
        .iter()
        .take_while(|digit: &&u8| **digit == b'0')
        .count();
    let whole: &[u8] = &whole[leading_zeros..];
    let whole_groups: usize = whole.len().div_ceil(group);
    let mut padded: Vec<u8> = vec![b'0'; whole_groups * group - whole.len()];
    padded.extend_from_slice(whole);
    padded.extend_from_slice(fraction);
    padded.resize(
        padded.len() + fraction.len().div_ceil(group) * group - fraction.len(),
        b'0',
    );
    let mut digits: Vec<i16> = padded.chunks(group).map(group_value).collect();
    let leading: usize = digits
        .iter()
        .take_while(|digit: &&i16| **digit == 0)
        .count();
    digits.drain(..leading);
    while digits.last() == Some(&0) {
        digits.pop();
    }
    let weight: i16 = match digits.is_empty() {
        true => 0,
        false => whole_groups as i16 - 1 - leading as i16,
    };
    let sign: u16 = match negative && !digits.is_empty() {
        true => NUMERIC_NEGATIVE,
        false => NUMERIC_POSITIVE,
    };
    let mut bytes: Vec<u8> = Vec::with_capacity(NUMERIC_HEADER_BYTES + 2 * digits.len());
    bytes.extend_from_slice(&(digits.len() as i16).to_be_bytes());
    bytes.extend_from_slice(&weight.to_be_bytes());
    bytes.extend_from_slice(&sign.to_be_bytes());
    bytes.extend_from_slice(&(fraction.len() as u16).to_be_bytes());
    for digit in digits {
        bytes.extend_from_slice(&digit.to_be_bytes());
    }
    Some(bytes)
}

/// The base-10000 digit `chunk`'s four decimal digits make.
fn group_value(chunk: &[u8]) -> i16 {
    chunk.iter().fold(0, |value: i16, digit: &u8| {
        value * 10 + i16::from(digit - b'0')
    })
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

/// `info` with the type modifier `field`'s `TYPMOD_METADATA` holds, as it is otherwise.
fn with_typmod(info: FieldInfo, field: &FieldRef) -> FieldInfo {
    match field
        .metadata()
        .get(TYPMOD_METADATA)
        .map(|typmod| typmod.parse::<i32>())
    {
        Some(Ok(typmod)) => info.with_type_modifier(typmod),
        _ => info,
    }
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

/// The values of a row's `data`, each a length and its bytes, or a length of -1 for NULL, with each value `binary` marks rewritten from its text to binary `numeric`, and each `nulls` marks written as NULL; none when `data` holds other than one value per column, or a marked value is no number.
fn written_values(data: &[u8], binary: &[bool], nulls: &[bool]) -> Option<Vec<u8>> {
    let mut output: Vec<u8> = Vec::with_capacity(data.len());
    let mut rest: &[u8] = data;
    for (rewrite, null) in binary.iter().zip(nulls) {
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
