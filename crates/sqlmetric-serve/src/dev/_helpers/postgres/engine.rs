//! What `sqlmetric-engine` answers for dev: the statements of a client's SQL it reads, the ones it binds, and its rows written as dev writes every query's rows. A statement it does not bind runs on DataFusion, whole.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::array::{
    ArrayRef, BooleanArray, Float32Array, Float64Array, Int16Array, Int32Array, Int64Array,
    StringArray,
};
use datafusion::arrow::datatypes::{DataType, Field, Schema};
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::common::{DataFusionError, ParamValues, ScalarValue};
use num_bigint::BigInt;
use pgwire::api::portal::{Format, Portal};
use pgwire::api::results::{FieldInfo, Response};
use pgwire::api::{DEFAULT_NAME, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::{
    EngineError, Numeric, PgType, Prepared, Statement, Value, execute, parse_statements, prepare,
    type_oid, value_from_text, value_text,
};

use crate::dev::_helpers::postgres::numeric_encoder::{encoded_batches, numeric_fields};
use crate::dev::constants::{
    NUMERIC_METADATA, PROTOCOL_VIOLATION, TYPMOD_METADATA, UNDEFINED_PARAMETER,
};

/// The types the engine computes with, as pgwire names them.
const ENGINE_TYPES: [(Type, PgType); 8] = [
    (Type::BOOL, PgType::Bool),
    (Type::INT2, PgType::Int2),
    (Type::INT4, PgType::Int4),
    (Type::INT8, PgType::Int8),
    (Type::FLOAT4, PgType::Float4),
    (Type::FLOAT8, PgType::Float8),
    (Type::NUMERIC, PgType::Numeric),
    (Type::TEXT, PgType::Text),
];

/// The engine's reading of each of the `count` statements dev's client parser reads in `sql`, in order: none for each when the engine's parser reads another number of statements or refuses `sql`.
pub(crate) fn engine_statements(sql: &str, count: usize) -> Vec<Option<Statement>> {
    match parse_statements(sql) {
        Some(statements) if statements.len() == count => statements.into_iter().map(Some).collect(),
        _ => vec![None; count],
    }
}

/// `statement` prepared by the engine with parameters of the `declared` types, none where the client left one to infer: none when the engine does not bind it, or a declared type is one it does not compute with; PostgreSQL's error when the engine refuses it as PostgreSQL does.
pub(crate) fn engine_prepared(
    statement: Option<&Statement>,
    declared: &[Option<Type>],
) -> PgWireResult<Option<Arc<Prepared>>> {
    let Some(statement) = statement else {
        return Ok(None);
    };
    let mut types: Vec<Option<PgType>> = Vec::with_capacity(declared.len());
    for wire in declared {
        match wire.as_ref().filter(|wire| **wire != Type::UNKNOWN) {
            None => types.push(None),
            Some(wire) => match ENGINE_TYPES.iter().find(|(known, _)| known == wire) {
                Some((_, pg_type)) => types.push(Some(*pg_type)),
                None => return Ok(None),
            },
        }
    }
    prepare(statement, &types)
        .map(|prepared| prepared.map(Arc::new))
        .map_err(refused)
}

/// The pgwire types of `prepared`'s parameters.
pub(crate) fn engine_parameter_types(prepared: &Prepared) -> Vec<Type> {
    prepared
        .parameters
        .iter()
        .map(|pg_type| Type::from_oid(type_oid(*pg_type)).unwrap_or(Type::UNKNOWN))
        .collect()
}

/// The fields `prepared` answers in `format`, as RowDescription and Describe describe them.
pub(crate) fn engine_fields(prepared: &Prepared, format: &Format) -> PgWireResult<Vec<FieldInfo>> {
    numeric_fields(&engine_schema(prepared), format)
}

/// `prepared`'s rows with `parameters`, in `format`, written as dev writes rows.
pub(crate) fn engine_response(
    prepared: &Prepared,
    parameters: &[Value],
    format: &Format,
    options: Option<Arc<FormatOptions>>,
) -> PgWireResult<Response> {
    let rows: Vec<Vec<Value>> = execute(prepared, parameters).map_err(refused)?;
    let schema: Schema = engine_schema(prepared);
    let columns: Vec<ArrayRef> = prepared
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| column_array(column.sql_type.pg_type, &rows, index))
        .collect();
    let batch: RecordBatch = RecordBatch::try_new_with_options(
        Arc::new(schema.clone()),
        columns,
        &datafusion::arrow::record_batch::RecordBatchOptions::new()
            .with_row_count(Some(rows.len())),
    )
    .map_err(|error| PgWireError::ApiError(Box::new(error)))?;
    let batches = futures::stream::iter([Ok::<RecordBatch, DataFusionError>(batch)]);
    encoded_batches(&schema, batches, format, options).map(Response::Query)
}

/// `prepared`'s rows for a simple query, which binds no parameters: refused with 42P02, as PostgreSQL refuses it, naming the first parameter `prepared` reads, when it reads one.
pub(crate) fn engine_simple_response(
    prepared: &Prepared,
    options: Option<Arc<FormatOptions>>,
) -> PgWireResult<Response> {
    if let Some(index) = prepared.first_parameter {
        return Err(refused(EngineError {
            code: UNDEFINED_PARAMETER,
            message: format!("there is no parameter ${}", index + 1),
        }));
    }
    engine_response(prepared, &[], &Format::UnifiedText, options)
}

/// The values a portal binds to `prepared`'s parameters, each read as its type in the format the client wrote it; refused with 08P01, as PostgreSQL refuses a Bind, when it supplies another number of them.
pub(crate) fn engine_parameters<S>(
    portal: &Portal<S>,
    prepared: &Prepared,
) -> PgWireResult<Vec<Value>> {
    if portal.parameters.len() != prepared.parameters.len() {
        return Err(refused(EngineError {
            code: PROTOCOL_VIOLATION,
            message: format!(
                "bind message supplies {} parameters, but prepared statement \"{}\" requires {}",
                portal.parameters.len(),
                match portal.statement.id.as_str() {
                    DEFAULT_NAME => "",
                    name => name,
                },
                prepared.parameters.len()
            ),
        }));
    }
    prepared
        .parameters
        .iter()
        .enumerate()
        .map(|(index, pg_type)| match portal.parameters.get(index) {
            Some(Some(bytes)) => match portal.parameter_format.is_binary(index) {
                true => binary_value(bytes, *pg_type),
                false => {
                    value_from_text(&String::from_utf8_lossy(bytes), *pg_type).map_err(refused)
                }
            },
            _ => Ok(Value::Null),
        })
        .collect()
}

/// The Arrow schema dev writes `prepared`'s rows in: a `numeric` as its text marked `NUMERIC_METADATA`, and each type modifier in `TYPMOD_METADATA`.
fn engine_schema(prepared: &Prepared) -> Schema {
    Schema::new(
        prepared
            .columns
            .iter()
            .map(|column| {
                let mut metadata: HashMap<String, String> = HashMap::new();
                if column.sql_type.pg_type == PgType::Numeric {
                    metadata.insert(NUMERIC_METADATA.to_owned(), String::new());
                }
                if column.sql_type.typmod != -1 {
                    metadata.insert(
                        TYPMOD_METADATA.to_owned(),
                        column.sql_type.typmod.to_string(),
                    );
                }
                Field::new(&column.name, arrow_type(column.sql_type.pg_type), true)
                    .with_metadata(metadata)
            })
            .collect::<Vec<Field>>(),
    )
}

/// The Arrow type dev writes a value of `pg_type` from.
fn arrow_type(pg_type: PgType) -> DataType {
    match pg_type {
        PgType::Bool => DataType::Boolean,
        PgType::Int2 => DataType::Int16,
        PgType::Int4 => DataType::Int32,
        PgType::Int8 => DataType::Int64,
        PgType::Float4 => DataType::Float32,
        PgType::Float8 => DataType::Float64,
        _ => DataType::Utf8,
    }
}

/// Column `index` of `rows`, each value of `pg_type` or NULL.
fn column_array(pg_type: PgType, rows: &[Vec<Value>], index: usize) -> ArrayRef {
    let values = rows.iter().map(|row| &row[index]);
    match pg_type {
        PgType::Bool => Arc::new(
            values
                .map(|value| match value {
                    Value::Bool(value) => Some(*value),
                    _ => None,
                })
                .collect::<BooleanArray>(),
        ),
        PgType::Int2 => Arc::new(
            values
                .map(|value| match value {
                    Value::Int2(value) => Some(*value),
                    _ => None,
                })
                .collect::<Int16Array>(),
        ),
        PgType::Int4 => Arc::new(
            values
                .map(|value| match value {
                    Value::Int4(value) => Some(*value),
                    _ => None,
                })
                .collect::<Int32Array>(),
        ),
        PgType::Int8 => Arc::new(
            values
                .map(|value| match value {
                    Value::Int8(value) => Some(*value),
                    _ => None,
                })
                .collect::<Int64Array>(),
        ),
        PgType::Float4 => Arc::new(
            values
                .map(|value| match value {
                    Value::Float4(value) => Some(*value),
                    _ => None,
                })
                .collect::<Float32Array>(),
        ),
        PgType::Float8 => Arc::new(
            values
                .map(|value| match value {
                    Value::Float8(value) => Some(*value),
                    _ => None,
                })
                .collect::<Float64Array>(),
        ),
        _ => Arc::new(values.map(value_text).collect::<StringArray>()),
    }
}

/// A parameter's binary bytes read as a value of `pg_type`, as PostgreSQL's receive function for the type reads them; refused with 08P01 when they are not one.
fn binary_value(bytes: &[u8], pg_type: PgType) -> PgWireResult<Value> {
    let malformed = || {
        refused(EngineError {
            code: PROTOCOL_VIOLATION,
            message: "incorrect binary data format in bind parameter".to_owned(),
        })
    };
    let fixed = |width: usize| match bytes.len() == width {
        true => Ok(bytes),
        false => Err(malformed()),
    };
    match pg_type {
        PgType::Bool => fixed(1).map(|bytes| Value::Bool(bytes[0] != 0)),
        PgType::Int2 => fixed(2).map(|bytes| Value::Int2(i16::from_be_bytes([bytes[0], bytes[1]]))),
        PgType::Int4 => fixed(4)
            .map(|bytes| Value::Int4(i32::from_be_bytes(bytes.try_into().unwrap_or_default()))),
        PgType::Int8 => fixed(8)
            .map(|bytes| Value::Int8(i64::from_be_bytes(bytes.try_into().unwrap_or_default()))),
        PgType::Float4 => fixed(4)
            .map(|bytes| Value::Float4(f32::from_be_bytes(bytes.try_into().unwrap_or_default()))),
        PgType::Float8 => fixed(8)
            .map(|bytes| Value::Float8(f64::from_be_bytes(bytes.try_into().unwrap_or_default()))),
        PgType::Numeric => binary_numeric(bytes)
            .map(Value::Numeric)
            .ok_or_else(malformed),
        _ => Ok(Value::Text(String::from_utf8_lossy(bytes).into_owned())),
    }
}

/// PostgreSQL's binary `numeric`: its count of base-10000 digits, the weight of the first, its sign, its display scale, then the digits; NaN and the infinities by their signs.
fn binary_numeric(bytes: &[u8]) -> Option<Numeric> {
    let word = |at: usize| {
        bytes
            .get(at..at + 2)
            .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
    };
    let (count, weight, sign, scale) = (
        word(0)?,
        i16::from_be_bytes(word(2)?.to_be_bytes()),
        word(4)?,
        word(6)?,
    );
    match sign {
        0xC000 => return Some(Numeric::NaN),
        0xD000 => return Some(Numeric::PositiveInfinity),
        0xF000 => return Some(Numeric::NegativeInfinity),
        0x0000 | 0x4000 => {}
        _ => return None,
    }
    let digits: BigInt = (0..usize::from(count)).try_fold(BigInt::ZERO, |sum, index| {
        Some(sum * 10_000 + word(8 + index * 2)?)
    })?;
    let held: i64 = 4 * (i64::from(count) - 1 - i64::from(weight));
    let shift: i64 = i64::from(scale) - held;
    let ten: BigInt = BigInt::from(10);
    let Ok(power) = u32::try_from(shift.unsigned_abs()) else {
        return None;
    };
    let digits: BigInt = match shift >= 0 {
        true => digits * ten.pow(power),
        false => digits / ten.pow(power),
    };
    Some(Numeric::Finite {
        digits: match sign {
            0x4000 => -digits,
            _ => digits,
        },
        scale: u32::from(scale),
    })
}

/// The engine's `error` as PostgreSQL reports it, with its SQLSTATE, at whichever protocol step it is raised.
fn refused(error: EngineError) -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        error.code.to_owned(),
        error.message,
    )))
}

/// `values` as the parameters dev's hooks read, such as the query log: each as its text, NULL as NULL.
pub(crate) fn engine_param_values(values: &[Value]) -> ParamValues {
    ParamValues::List(
        values
            .iter()
            .map(|value| ScalarValue::Utf8(value_text(value)).into())
            .collect(),
    )
}
