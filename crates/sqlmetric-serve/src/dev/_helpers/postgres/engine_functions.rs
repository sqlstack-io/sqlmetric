//! The catalog functions dev computes for the engine, each answering as the one registered on DataFusion answers it, typed as PostgreSQL 17 types it: the session's database and schema, a role's name, a type's name, privileges every client holds, relation sizes of 0, an expression tree's text, which dev does not deparse, a recorded column's description and index's definition, a quoted identifier, and `information_schema`'s helpers that read a type's precision, scale and seconds' places from its modifier.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use sqlmetric_engine::values::models::CatalogType;
use sqlmetric_engine::{CatalogFunction, EngineError, PgType, SqlType, Value};

use crate::dev::_helpers::postgres::catalog_functions::{
    column_descriptions, datetime_precision, index_definition, index_definitions,
    numeric_precision, numeric_scale, role_name,
};
use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::signatures::{quote_identifier, written_type};
use crate::dev::constants::{
    DATABASE, DATETIME_PRECISION_FUNCTION, INFORMATION_SCHEMA, NUMERIC_PRECISION_FUNCTION,
    NUMERIC_SCALE_FUNCTION, PRIVILEGE_FUNCTIONS, SCHEMA, ZERO_SIZE_FUNCTIONS,
};
use crate::dev::models::IndexColumns;

/// Each recorded index's columns, by its oid, read once; none when the recorded catalog cannot be read.
static INDEXES: OnceLock<BTreeMap<i64, IndexColumns>> = OnceLock::new();

/// Each recorded column's description, by its table's oid and its number, read once; none when the recorded catalog cannot be read.
static DESCRIPTIONS: OnceLock<BTreeMap<(i64, i64), String>> = OnceLock::new();

/// A catalog function's answer over its arguments' values.
type Answer = Box<dyn Fn(&[Value]) -> Value + Send + Sync>;

/// One catalog function: its name, the types it takes, the type it answers, whether a NULL argument answers NULL without it, and its answer.
struct Catalogued {
    name: String,
    takes: Vec<SqlType>,
    result: PgType,
    strict: bool,
    answer: Answer,
}

impl std::fmt::Debug for Catalogued {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Catalogued")
            .field("name", &self.name)
            .field("takes", &self.takes)
            .field("result", &self.result)
            .field("strict", &self.strict)
            .finish_non_exhaustive()
    }
}

impl CatalogFunction for Catalogued {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn takes(&self) -> Vec<SqlType> {
        self.takes.clone()
    }

    fn result(&self) -> SqlType {
        typed(self.result)
    }

    fn strict(&self) -> bool {
        self.strict
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        Ok((self.answer)(args))
    }
}

/// `pg_type` with no type modifier.
fn typed(pg_type: PgType) -> SqlType {
    SqlType {
        pg_type,
        typmod: -1,
    }
}

/// An argument of `pg_type` as an object-naming argument takes it: an integer as an `oid`, as PostgreSQL casts it implicitly, an untyped literal or `character varying` as `text`, and an `oid`, a `name` or text as it is; none for another type.
fn naming(pg_type: PgType) -> Option<PgType> {
    match pg_type {
        PgType::Int2 | PgType::Int4 | PgType::Int8 | PgType::Oid => Some(PgType::Oid),
        PgType::Unknown | PgType::Text | PgType::Varchar => Some(PgType::Text),
        PgType::Name => Some(PgType::Name),
        _ => None,
    }
}

/// An `oid` argument's value as a number.
fn oid_of(value: &Value) -> Option<i64> {
    match value {
        Value::Oid(oid) => Some(i64::from(*oid)),
        _ => None,
    }
}

/// An `integer` argument's value as a number.
fn integer_of(value: &Value) -> Option<i64> {
    match value {
        Value::Int4(integer) => Some(i64::from(*integer)),
        _ => None,
    }
}

/// Whether an argument of `pg_type` is one PostgreSQL casts implicitly to `integer`.
fn integer_like(pg_type: &PgType) -> bool {
    matches!(pg_type, PgType::Int2 | PgType::Int4 | PgType::Unknown)
}

/// The recorded catalog's `read`, read once into `cell`; empty when the recorded catalog cannot be read.
fn recorded<T: Default, E>(
    cell: &'static OnceLock<T>,
    read: fn(&BTreeMap<String, crate::dev::models::RecordedRelation>) -> Result<T, E>,
) -> &'static T {
    cell.get_or_init(|| {
        let Ok(catalog) = recorded_catalog() else {
            return T::default();
        };
        let Ok(read) = read(&catalog) else {
            return T::default();
        };
        read
    })
}

/// `information_schema`'s helper `name(type, modifier)`, which reads a type's precision, scale or seconds' places from its modifier, as an `integer`; none for another name or argument types dev leaves to DataFusion.
fn type_helper(name: &str, types: &[PgType]) -> Option<Arc<dyn CatalogFunction>> {
    let read: fn(i64, i64) -> Option<i64> = match name {
        NUMERIC_PRECISION_FUNCTION => numeric_precision,
        NUMERIC_SCALE_FUNCTION => numeric_scale,
        DATETIME_PRECISION_FUNCTION => datetime_precision,
        _ => return None,
    };
    let [type_oid, modifier] = types else {
        return None;
    };
    if !(oid_like(type_oid) && integer_like(modifier)) {
        return None;
    }
    catalogued(
        format!("{INFORMATION_SCHEMA}.{name}"),
        &[PgType::Oid, PgType::Int4],
        PgType::Int4,
        Box::new(move |args| {
            let (Some(type_oid), Some(modifier)) = (oid_of(&args[0]), integer_of(&args[1])) else {
                return Value::Null;
            };
            let Some(answer) = read(type_oid, modifier) else {
                return Value::Null;
            };
            let Ok(answer) = i32::try_from(answer) else {
                return Value::Null;
            };
            Value::Int4(answer)
        }),
    )
}

/// A strict catalog function named `name`, taking `takes` and answering `result` with `answer`.
fn catalogued(
    name: String,
    takes: &[PgType],
    result: PgType,
    answer: Answer,
) -> Option<Arc<dyn CatalogFunction>> {
    Some(Arc::new(Catalogued {
        name,
        takes: takes.iter().copied().map(typed).collect(),
        result,
        strict: true,
        answer,
    }))
}

/// Whether an argument of `pg_type` is one PostgreSQL casts implicitly to `oid`.
fn oid_like(pg_type: &PgType) -> bool {
    *pg_type == PgType::Unknown || naming(*pg_type) == Some(PgType::Oid)
}

/// The catalog function `name`, in `schema` when the call names one other than `pg_catalog`, called over arguments of `args`, as dev computes it; none for a function or argument types dev leaves to DataFusion.
pub(crate) fn engine_function(
    schema: Option<&str>,
    name: &str,
    args: &[SqlType],
) -> Option<Arc<dyn CatalogFunction>> {
    let types: Vec<PgType> = args.iter().map(|arg| arg.pg_type).collect();
    match schema {
        None => {}
        Some(INFORMATION_SCHEMA) => return type_helper(name, &types),
        Some(_) => return None,
    }
    let function =
        |takes: &[PgType], result: PgType, strict: bool, answer: fn(&[Value]) -> Value| {
            Some(Arc::new(Catalogued {
                name: name.to_owned(),
                takes: takes.iter().copied().map(typed).collect(),
                result,
                strict,
                answer: Box::new(answer),
            }) as Arc<dyn CatalogFunction>)
        };
    match (name, types.as_slice()) {
        ("current_database", []) => function(&[], PgType::Name, true, |_| {
            Value::Text(DATABASE.to_owned())
        }),
        ("current_schema", []) => {
            function(&[], PgType::Name, true, |_| Value::Text(SCHEMA.to_owned()))
        }
        ("pg_get_userbyid", [arg]) if oid_like(arg) => {
            function(&[PgType::Oid], PgType::Name, true, |args| {
                oid_of(&args[0]).map_or(Value::Null, |oid| Value::Text(role_name(oid)))
            })
        }
        ("format_type", [oid, modifier])
            if oid_like(oid)
                && matches!(modifier, PgType::Int2 | PgType::Int4 | PgType::Unknown) =>
        {
            function(&[PgType::Oid, PgType::Int4], PgType::Text, false, |args| {
                let modifier: Option<i64> = match &args[1] {
                    Value::Int4(modifier) => Some(i64::from(*modifier)),
                    _ => None,
                };
                oid_of(&args[0]).map_or(Value::Null, |oid| Value::Text(written_type(oid, modifier)))
            })
        }
        (_, [arg]) if ZERO_SIZE_FUNCTIONS.contains(&name) && oid_like(arg) => {
            function(&[PgType::Oid], PgType::Int8, true, |_| Value::Int8(0))
        }
        (_, [_, _] | [_, _, _]) if PRIVILEGE_FUNCTIONS.contains(&name) => {
            let takes: Vec<PgType> = types
                .iter()
                .map(|each| naming(*each))
                .collect::<Option<_>>()?;
            function(&takes, PgType::Bool, true, |_| Value::Bool(true))
        }
        (
            "pg_get_expr",
            [
                PgType::Catalog(CatalogType::PgNodeTree),
                relation,
                rest @ ..,
            ],
        ) if oid_like(relation) && matches!(rest, [] | [PgType::Bool]) => {
            let takes: Vec<PgType> = [PgType::Catalog(CatalogType::PgNodeTree), PgType::Oid]
                .into_iter()
                .chain(rest.iter().copied())
                .collect();
            function(&takes, PgType::Text, true, |_| Value::Null)
        }
        ("quote_ident", [PgType::Text | PgType::Varchar | PgType::Name | PgType::Unknown]) => {
            function(&[PgType::Text], PgType::Text, true, |args| match &args[0] {
                Value::Text(identifier) => Value::Text(quote_identifier(identifier)),
                _ => Value::Null,
            })
        }
        ("col_description", [table, number]) if oid_like(table) && integer_like(number) => {
            let descriptions = recorded(&DESCRIPTIONS, column_descriptions);
            catalogued(
                name.to_owned(),
                &[PgType::Oid, PgType::Int4],
                PgType::Text,
                Box::new(move |args| {
                    let (Some(table), Some(number)) = (oid_of(&args[0]), integer_of(&args[1]))
                    else {
                        return Value::Null;
                    };
                    descriptions
                        .get(&(table, number))
                        .cloned()
                        .map_or(Value::Null, Value::Text)
                }),
            )
        }
        ("pg_get_indexdef", [index, rest @ ..])
            if oid_like(index)
                && match rest {
                    [] => true,
                    [number, pretty] => {
                        integer_like(number) && matches!(pretty, PgType::Bool | PgType::Unknown)
                    }
                    _ => false,
                } =>
        {
            let indexes = recorded(&INDEXES, index_definitions);
            let takes: &[PgType] = match rest {
                [] => &[PgType::Oid],
                _ => &[PgType::Oid, PgType::Int4, PgType::Bool],
            };
            catalogued(
                name.to_owned(),
                takes,
                PgType::Text,
                Box::new(move |args| {
                    let Some(index) = oid_of(&args[0]).and_then(|oid| indexes.get(&oid)) else {
                        return Value::Null;
                    };
                    let number: i64 = args.get(1).and_then(integer_of).unwrap_or(0);
                    let pretty: bool = matches!(args.get(2), Some(Value::Bool(true)));
                    Value::Text(index_definition(index, number, pretty))
                }),
            )
        }
        _ => None,
    }
}
