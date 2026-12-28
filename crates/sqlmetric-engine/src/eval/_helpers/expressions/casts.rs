//! A value cast to another of the engine's types, as PostgreSQL 17's casts convert it.

use crate::constants::{
    FLOAT4_DIGITS, FLOAT8_DIGITS, MAX_TIME_PRECISION, NUMERIC_VALUE_OUT_OF_RANGE, VARHDRSZ,
};
use crate::errors::EngineError;
use crate::eval::_helpers::numbers::floats::{float, narrowed};
use crate::eval::_helpers::numbers::integers::{integer, integer_of};
use crate::eval::_helpers::numbers::numeric_conversions::{
    numeric_from_float, numeric_from_integer, numeric_to_float, numeric_to_integer,
    numeric_with_typmod,
};
use crate::eval::_helpers::temporal::casts::temporal_cast;
use crate::values::main::value_from_text::value_from_text;
use crate::values::main::value_text::value_text;
use crate::values::models::{CatalogType, Numeric, PgType, Session, SqlType, Value};

/// `value` cast to `target` in `session`: between number types as PostgreSQL rounds and range-checks them, `boolean` and `integer` both ways, among dates, times and timestamps, text through the target's input function, anything to text through its output function, an integer to an `oid` by its 32 bits (a `bigint` refused with 22003 outside the range) and back, a `numeric` held by `target`'s modifier, and a `character varying` or `character` cut to its length and a `character` padded to it.
pub(crate) fn cast_value(
    value: Value,
    target: SqlType,
    session: &Session,
) -> Result<Value, EngineError> {
    if let Some(cast) = temporal_cast(&value, target.pg_type, session) {
        return cast.map(|value| match (value, target.typmod) {
            (Value::TimestampTz(micros), typmod) if typmod != -1 => {
                Value::TimestampTz(timestamp_with_typmod(micros, typmod))
            }
            (value, _) => value,
        });
    }
    let converted: Value = match (&value, target.pg_type) {
        (Value::Null, _) => return Ok(Value::Null),
        (Value::Bool(value), PgType::Text | PgType::Varchar | PgType::Bpchar) => {
            Value::Text(value.to_string())
        }
        (_, PgType::Text | PgType::Varchar | PgType::Bpchar) => {
            Value::Text(value_text(&value, session).unwrap_or_default())
        }
        (Value::Text(text), pg_type) => value_from_text(text, pg_type, session)?,
        (Value::Bool(value), PgType::Int4) => Value::Int4(i32::from(*value)),
        (Value::Int4(value), PgType::Bool) => Value::Bool(*value != 0),
        (Value::Int8(whole), PgType::Oid) => u32::try_from(*whole)
            .map(Value::Oid)
            .map_err(|_| EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "OID out of range"))?,
        (Value::Int2(_) | Value::Int4(_), PgType::Oid) => {
            Value::Oid(integer(&value).unwrap_or_default() as i32 as u32)
        }
        (Value::Oid(oid), PgType::Int4) => Value::Int4(*oid as i32),
        (Value::Oid(oid), PgType::Int8) => Value::Int8(i64::from(*oid)),
        (Value::Numeric(number), pg_type) => from_numeric(number, pg_type)?,
        (Value::Float4(_) | Value::Float8(_), pg_type) => {
            from_float(float(&value).unwrap_or_default(), &value, pg_type)?
        }
        (_, pg_type) => match integer(&value) {
            Some(whole) => from_integer(whole, pg_type)?,
            None => value,
        },
    };
    match (converted, target) {
        (Value::Numeric(number), SqlType { typmod, .. }) if typmod != -1 => {
            numeric_with_typmod(number, typmod).map(Value::Numeric)
        }
        (Value::TimestampTz(micros), SqlType { typmod, .. }) if typmod != -1 => {
            Ok(Value::TimestampTz(timestamp_with_typmod(micros, typmod)))
        }
        (
            Value::Text(text),
            SqlType {
                pg_type, typmod, ..
            },
        ) if typmod != -1 => Ok(Value::Text(characters_with_typmod(text, pg_type, typmod))),
        (converted, _) => Ok(converted),
    }
}

/// `value`, of `from`, cast to `target` in `session`: an array, `int2vector` or `oidvector` into an array type element by element, as `array_map` casts it, a reg type read as its oid into an `oid` or an integer, an `inet` cast to text, `character varying` or `character` with its mask, as `network_show` writes it, and a `character` read without its trailing spaces first, as PostgreSQL's casts from `character` read it, except into `"char"` or another `character`, whose casts read its text as written.
pub(crate) fn cast_evaluated(
    from: PgType,
    value: Value,
    target: SqlType,
    session: &Session,
) -> Result<Value, EngineError> {
    if let (Some(element), PgType::Array(target_element)) = (from.element_type(), target.pg_type)
        && let Value::Array(mut array) = value
    {
        let element_target: SqlType = SqlType {
            pg_type: *target_element,
            typmod: -1,
            domain: None,
        };
        array.items = std::mem::take(&mut array.items)
            .into_iter()
            .map(|item| match item {
                Value::Null => Ok(Value::Null),
                item => cast_evaluated(element, item, element_target, session),
            })
            .collect::<Result<_, _>>()?;
        array.vector = false;
        return Ok(Value::Array(array));
    }
    let value: Value = match (from, value) {
        (
            PgType::Catalog(
                CatalogType::RegProc
                | CatalogType::RegProcedure
                | CatalogType::RegClass
                | CatalogType::RegType
                | CatalogType::RegNamespace,
            ),
            Value::Catalog(value),
        ) => match (value.oid(), target.pg_type) {
            (Some(oid), PgType::Oid | PgType::Int4 | PgType::Int8) => Value::Oid(oid),
            _ => Value::Catalog(value),
        },
        (PgType::Catalog(CatalogType::Inet), Value::Catalog(value))
            if matches!(
                target.pg_type,
                PgType::Text | PgType::Varchar | PgType::Bpchar
            ) =>
        {
            Value::Text(match value.binary.as_deref() {
                Some([_, bits, ..]) if !value.text.contains('/') => {
                    format!("{}/{bits}", value.text)
                }
                _ => value.text,
            })
        }
        (PgType::Bpchar, Value::Text(text))
            if !matches!(target.pg_type, PgType::Char | PgType::Bpchar) =>
        {
            Value::Text(text.trim_end_matches(' ').to_owned())
        }
        (_, value) => value,
    };
    cast_value(value, target, session)
}

/// `text` held by a `character varying` or `character` of modifier `typmod`, as an explicit cast holds it: its first `typmod - 4` characters, and a `character`'s padded with spaces to that many.
fn characters_with_typmod(text: String, pg_type: PgType, typmod: i32) -> String {
    let length: usize = usize::try_from(typmod - VARHDRSZ).unwrap_or_default();
    let mut kept: String = text.chars().take(length).collect();
    if pg_type == PgType::Bpchar {
        let padding: usize = length.saturating_sub(kept.chars().count());
        kept.extend(std::iter::repeat_n(' ', padding));
    }
    kept
}

/// A finite timestamp's microseconds rounded to `typmod` fractional digits, half away from zero, as `AdjustTimestampForTypmod` rounds them; an infinite one kept.
fn timestamp_with_typmod(micros: i64, typmod: i32) -> i64 {
    let kept: u32 = u32::try_from(typmod).map_or(0, |typmod| typmod.min(MAX_TIME_PRECISION));
    let scale: i64 = 10_i64.pow(MAX_TIME_PRECISION - kept);
    match micros {
        i64::MAX | i64::MIN => micros,
        micros if micros >= 0 => (micros + scale / 2) / scale * scale,
        micros => -((-micros + scale / 2) / scale * scale),
    }
}

/// An integer cast to `pg_type`.
fn from_integer(whole: i64, pg_type: PgType) -> Result<Value, EngineError> {
    match pg_type {
        PgType::Float4 => Ok(Value::Float4(whole as f32)),
        PgType::Float8 => Ok(Value::Float8(whole as f64)),
        PgType::Numeric => Ok(Value::Numeric(numeric_from_integer(whole))),
        pg_type => integer_of(i128::from(whole), pg_type),
    }
}

/// A float, `value` as it was, cast to `pg_type`: to an integer rounded half to even, refused with 22003 when NaN, infinite or outside the type; to `real` refused when it overflows or underflows; to `numeric` through its text with the type's significant digits.
fn from_float(number: f64, value: &Value, pg_type: PgType) -> Result<Value, EngineError> {
    let single: bool = matches!(value, Value::Float4(_));
    match pg_type {
        PgType::Float8 => Ok(Value::Float8(number)),
        PgType::Float4 if single => Ok(value.clone()),
        PgType::Float4 => narrowed(number).map(Value::Float4),
        PgType::Numeric => Ok(Value::Numeric(numeric_from_float(
            number,
            match single {
                true => FLOAT4_DIGITS,
                false => FLOAT8_DIGITS,
            },
        ))),
        pg_type => {
            let rounded: f64 = number.round_ties_even();
            let name: &str = match pg_type {
                PgType::Int2 => "smallint",
                PgType::Int4 => "integer",
                _ => "bigint",
            };
            let fits: bool =
                rounded.is_finite() && rounded >= -(2f64.powi(63)) && rounded < 2f64.powi(63);
            match fits {
                true => integer_of(i128::from(rounded as i64), pg_type),
                false => Err(EngineError::new(
                    NUMERIC_VALUE_OUT_OF_RANGE,
                    format!("{name} out of range"),
                )),
            }
        }
    }
}

/// A `numeric` cast to `pg_type`.
fn from_numeric(number: &Numeric, pg_type: PgType) -> Result<Value, EngineError> {
    match pg_type {
        PgType::Numeric => Ok(Value::Numeric(number.clone())),
        PgType::Float8 => numeric_to_float(number, "double precision", |text| {
            text.parse::<f64>().unwrap_or(f64::NAN)
        })
        .map(Value::Float8),
        PgType::Float4 => numeric_to_float(number, "real", |text| {
            f64::from(text.parse::<f32>().unwrap_or(f32::NAN))
        })
        .map(|value| Value::Float4(value as f32)),
        PgType::Int2 => numeric_to_integer(number, "smallint", i16::MIN.into(), i16::MAX.into())
            .map(|whole| Value::Int2(i16::try_from(whole).unwrap_or_default())),
        PgType::Int4 => numeric_to_integer(number, "integer", i32::MIN.into(), i32::MAX.into())
            .map(|whole| Value::Int4(i32::try_from(whole).unwrap_or_default())),
        _ => numeric_to_integer(number, "bigint", i64::MIN, i64::MAX).map(Value::Int8),
    }
}
