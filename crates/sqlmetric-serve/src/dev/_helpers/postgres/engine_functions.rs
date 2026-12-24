//! The catalog functions dev computes for the engine, each answering as the one registered on DataFusion answers it, typed as PostgreSQL 17 types it: the session's database and schema, a role's name, a type's name, privileges every client holds, relation sizes of 0, and an expression tree's text, which dev does not deparse.

use std::sync::Arc;

use sqlmetric_engine::values::models::CatalogType;
use sqlmetric_engine::{CatalogFunction, PgType, SqlType, Value};

use crate::dev::_helpers::postgres::catalog_functions::role_name;
use crate::dev::_helpers::postgres::signatures::written_type;
use crate::dev::constants::{DATABASE, PRIVILEGE_FUNCTIONS, SCHEMA, ZERO_SIZE_FUNCTIONS};

/// One catalog function: the types it takes, the type it answers, whether a NULL argument answers NULL without it, and its answer.
#[derive(Debug)]
struct Catalogued {
    takes: Vec<SqlType>,
    result: PgType,
    strict: bool,
    answer: fn(&[Value]) -> Value,
}

impl CatalogFunction for Catalogued {
    fn takes(&self) -> Vec<SqlType> {
        self.takes.clone()
    }

    fn result(&self) -> SqlType {
        typed(self.result)
    }

    fn strict(&self) -> bool {
        self.strict
    }

    fn call(&self, args: &[Value]) -> Value {
        (self.answer)(args)
    }
}

/// `pg_type` with no type modifier.
fn typed(pg_type: PgType) -> SqlType {
    SqlType {
        pg_type,
        typmod: -1,
    }
}

/// An argument of `pg_type` as an object-naming argument takes it: an integer as an `oid`, as PostgreSQL casts it implicitly, an untyped literal as `text`, and an `oid`, a `name` or text as it is; none for another type.
fn naming(pg_type: PgType) -> Option<PgType> {
    match pg_type {
        PgType::Int2 | PgType::Int4 | PgType::Int8 | PgType::Oid => Some(PgType::Oid),
        PgType::Unknown | PgType::Text => Some(PgType::Text),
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

/// The catalog function `name` called over arguments of `args`, as dev computes it; none for a function or argument types dev leaves to DataFusion.
pub(crate) fn engine_function(name: &str, args: &[SqlType]) -> Option<Arc<dyn CatalogFunction>> {
    let types: Vec<PgType> = args.iter().map(|arg| arg.pg_type).collect();
    let function =
        |takes: &[PgType], result: PgType, strict: bool, answer: fn(&[Value]) -> Value| {
            Some(Arc::new(Catalogued {
                takes: takes.iter().copied().map(typed).collect(),
                result,
                strict,
                answer,
            }) as Arc<dyn CatalogFunction>)
        };
    let oid_like =
        |pg_type: &PgType| *pg_type == PgType::Unknown || naming(*pg_type) == Some(PgType::Oid);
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
        _ => None,
    }
}
