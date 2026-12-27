//! `value_wire`: a value as the bytes of a DataRow field, as PostgreSQL 17's output and send functions write it.

use crate::constants::{FEATURE_NOT_SUPPORTED, UNDEFINED_FUNCTION};
use crate::errors::EngineError;
use crate::values::main::numeric_text::numeric_text;
use crate::values::main::type_facts::type_facts;
use crate::values::main::value_text::value_text;
use crate::values::models::{ArrayValue, PgType, Session, Value};
use crate::wire::main::numeric_binary::numeric_binary;

/// `value`, of `pg_type`, written in binary when `binary`, else as text for `settings`; none for NULL. A date is sent as its days, a time and timestamps as their microseconds, an interval as its microseconds, days and months. An array is sent as `array_send` sends it, its elements sent in binary. A catalog value its type cannot send in binary is refused with 42883, as PostgreSQL refuses it once it sends that value.
pub fn value_wire(
    value: &Value,
    pg_type: PgType,
    binary: bool,
    settings: &Session,
) -> Result<Option<Vec<u8>>, EngineError> {
    if let (Value::Catalog(value), true) = (value, binary) {
        return match &value.binary {
            Some(bytes) => Ok(Some(bytes.clone())),
            None => Err(EngineError::new(
                UNDEFINED_FUNCTION,
                format!(
                    "no binary output function available for type {}",
                    type_facts(pg_type).name.trim_end_matches("[]")
                ),
            )),
        };
    }
    if let (Value::Array(array), true) = (value, binary) {
        let element: PgType = pg_type.element_type().unwrap_or(PgType::Unknown);
        return array_send(array, element, settings).map(Some);
    }
    if let (Value::Record(fields), true) = (value, binary) {
        return record_send(fields, pg_type, settings).map(Some);
    }
    Ok(match (value, binary) {
        (Value::Null, _) => None,
        (Value::Bool(value), true) => Some(vec![u8::from(*value)]),
        (Value::Bool(value), false) => Some(match value {
            true => b"t".to_vec(),
            false => b"f".to_vec(),
        }),
        (Value::Int2(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int4(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int8(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Int2(value), false) => Some(value.to_string().into_bytes()),
        (Value::Int4(value), false) => Some(value.to_string().into_bytes()),
        (Value::Int8(value), false) => Some(value.to_string().into_bytes()),
        (Value::Float4(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Float8(value), true) => Some(value.to_be_bytes().to_vec()),
        (Value::Numeric(value), true) => numeric_binary(numeric_text(value).as_bytes()),
        (Value::Numeric(value), false) => Some(numeric_text(value).into_bytes()),
        (Value::Text(value), _) => Some(value.clone().into_bytes()),
        (Value::Oid(oid), true) => Some(oid.to_be_bytes().to_vec()),
        (Value::Char(byte), true) => Some(vec![*byte]),
        (Value::Date(days), true) => Some(days.to_be_bytes().to_vec()),
        (Value::Time(micros) | Value::Timestamp(micros) | Value::TimestampTz(micros), true) => {
            Some(micros.to_be_bytes().to_vec())
        }
        (Value::Interval(interval), true) => Some(
            [
                interval.micros.to_be_bytes().as_slice(),
                interval.days.to_be_bytes().as_slice(),
                interval.months.to_be_bytes().as_slice(),
            ]
            .concat(),
        ),
        (
            Value::Float4(_)
            | Value::Float8(_)
            | Value::Date(_)
            | Value::Time(_)
            | Value::Timestamp(_)
            | Value::TimestampTz(_)
            | Value::Interval(_)
            | Value::Oid(_)
            | Value::Char(_)
            | Value::Catalog(_)
            | Value::Array(_)
            | Value::Record(_),
            false,
        ) => value_text(value, settings).map(String::into_bytes),
        (Value::Catalog(_) | Value::Array(_) | Value::Record(_), true) => None,
    })
}

/// `array`, of elements of `element`, as `array_send` writes it: its dimensions, whether it holds a NULL, its element type's oid, each dimension's length and lower bound, then each element sent in binary after its length, -1 for NULL.
fn array_send(
    array: &ArrayValue,
    element: PgType,
    settings: &Session,
) -> Result<Vec<u8>, EngineError> {
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend(
        i32::try_from(array.dims.len())
            .unwrap_or_default()
            .to_be_bytes(),
    );
    bytes.extend(i32::from(array.items.contains(&Value::Null)).to_be_bytes());
    bytes.extend(type_facts(element).oid.to_be_bytes());
    for dim in &array.dims {
        bytes.extend(dim.length.to_be_bytes());
        bytes.extend(dim.lower.to_be_bytes());
    }
    for item in &array.items {
        match value_wire(item, element, true, settings)? {
            None => bytes.extend((-1_i32).to_be_bytes()),
            Some(sent) => {
                bytes.extend(i32::try_from(sent.len()).unwrap_or(i32::MAX).to_be_bytes());
                bytes.extend(sent);
            }
        }
    }
    Ok(bytes)
}

/// A record of `fields`, of `pg_type`, as `record_send` writes it: its field count, then each field's type oid and its value sent in binary after its length, -1 for NULL. Refused with 0A000 for a record of `ROW(...)`, whose fields' types the engine does not track.
fn record_send(
    fields: &[Value],
    pg_type: PgType,
    settings: &Session,
) -> Result<Vec<u8>, EngineError> {
    let Some(fields_types) = pg_type.fields() else {
        return Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "sqlmetric dev sends a record built by ROW(...) only as text",
        ));
    };
    let types: Vec<PgType> = fields_types.iter().map(|(_, each)| *each).collect();
    let mut bytes: Vec<u8> = Vec::new();
    bytes.extend(
        i32::try_from(fields.len())
            .unwrap_or_default()
            .to_be_bytes(),
    );
    for (field, field_type) in fields.iter().zip(types) {
        bytes.extend(type_facts(field_type).oid.to_be_bytes());
        match value_wire(field, field_type, true, settings)? {
            None => bytes.extend((-1_i32).to_be_bytes()),
            Some(sent) => {
                bytes.extend(i32::try_from(sent.len()).unwrap_or(i32::MAX).to_be_bytes());
                bytes.extend(sent);
            }
        }
    }
    Ok(bytes)
}
