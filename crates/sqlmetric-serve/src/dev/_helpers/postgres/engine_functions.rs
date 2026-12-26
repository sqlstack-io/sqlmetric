//! The catalog functions dev computes for the engine, each answering as PostgreSQL 17 answers it, typed as PostgreSQL 17 types it: the session's database, schema, user, search path, settings and backend, the address dev listens on, the server's version, an encoding's name, a role's name, a type's name, privileges every client holds, relation sizes of 0, an expression tree's text, which dev does not deparse, a recorded column's description and index's definition, a quoted identifier, and `information_schema`'s helpers that read a type's precision, scale and seconds' places from its modifier.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use sqlmetric_engine::values::models::{ArrayDim, ArrayValue, CatalogType, CatalogValue};
use sqlmetric_engine::{CatalogFunction, EngineError, PgType, SqlType, Value};

use crate::dev::_helpers::postgres::catalog_functions::{
    column_descriptions, constraint_definitions, datetime_precision, index_definition,
    index_definitions, numeric_precision, numeric_scale, role_name,
};
use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::settings::current_setting_value;
use crate::dev::_helpers::postgres::signatures::{quote_identifier, written_type};
use crate::dev::constants::{
    BACKEND_PID, BOOTSTRAP_SUPERUSER, CURRENT_SETTING, DATABASE, DATETIME_PRECISION_FUNCTION,
    DEV_HOST, ENCODINGS, FEATURE_NOT_SUPPORTED, INFORMATION_SCHEMA, INTERNAL_ERROR, IPV4_HOST_BITS,
    NUMERIC_PRECISION_FUNCTION, NUMERIC_SCALE_FUNCTION, PG_CATALOG, PGSQL_AF_INET,
    PRIVILEGE_FUNCTIONS, SCHEMA, UNDEFINED_OBJECT, UNREAD_EXPRESSION, VERSION_TEXT,
    VISIBLE_IN_PG_CATALOG, ZERO_SIZE_FUNCTIONS,
};
use crate::dev::models::IndexColumns;
use crate::dev::types::SettingsSlot;

/// Each recorded index's columns, by its oid, read once; none when the recorded catalog cannot be read.
static INDEXES: OnceLock<BTreeMap<i64, IndexColumns>> = OnceLock::new();

/// Each recorded column's description, by its table's oid and its number, read once; none when the recorded catalog cannot be read.
static DESCRIPTIONS: OnceLock<BTreeMap<(i64, i64), String>> = OnceLock::new();

/// Each recorded constraint's definition, by its oid, read once; none when the recorded catalog cannot be read.
static CONSTRAINTS: OnceLock<BTreeMap<i64, String>> = OnceLock::new();

/// A catalog function's answer over its arguments' values, or the error PostgreSQL raises for them.
type Answer = Box<dyn Fn(&[Value]) -> Result<Value, EngineError> + Send + Sync>;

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

/// An argument of `pg_type` as an object-naming argument takes it: an integer or a reg type as an `oid`, as PostgreSQL casts it implicitly, an untyped literal or `character varying` as `text`, and an `oid`, a `name` or text as it is; none for another type.
fn naming(pg_type: PgType) -> Option<PgType> {
    match pg_type {
        PgType::Int2
        | PgType::Int4
        | PgType::Int8
        | PgType::Oid
        | PgType::Catalog(
            CatalogType::RegProc
            | CatalogType::RegProcedure
            | CatalogType::RegClass
            | CatalogType::RegType
            | CatalogType::RegNamespace,
        ) => Some(PgType::Oid),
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

/// `information_schema`'s helper `name(type, modifier)`, which reads a type's precision, scale or seconds' places from its modifier, as an `integer`; none for another name or argument types, which the engine refuses.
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
        move |args| {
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
        },
    )
}

/// A strict catalog function named `name`, taking `takes` and answering `result` with `answer`.
fn catalogued(
    name: String,
    takes: &[PgType],
    result: PgType,
    answer: impl Fn(&[Value]) -> Value + Send + Sync + 'static,
) -> Option<Arc<dyn CatalogFunction>> {
    Some(Arc::new(Catalogued {
        name,
        takes: takes.iter().copied().map(typed).collect(),
        result,
        strict: true,
        answer: Box::new(move |args| Ok(answer(args))),
    }))
}

/// Whether an argument of `pg_type` is one PostgreSQL casts implicitly to `text`.
fn text_like(pg_type: &PgType) -> bool {
    matches!(
        pg_type,
        PgType::Text | PgType::Varchar | PgType::Name | PgType::Unknown
    )
}

/// Whether an argument of `pg_type` is one PostgreSQL casts implicitly to `boolean`.
fn bool_like(pg_type: &PgType) -> bool {
    matches!(pg_type, PgType::Bool | PgType::Unknown)
}

/// `current_setting(name [, missing_ok])` over the connection's `settings` as the statement's rows run: the setting's value as `current_setting_value` reads it; for another name, NULL when `missing_ok` is true, else PostgreSQL's error.
fn current_setting(settings: &SettingsSlot, takes_flag: bool) -> Option<Arc<dyn CatalogFunction>> {
    let slot: SettingsSlot = Arc::clone(settings);
    let takes: Vec<SqlType> = [PgType::Text]
        .into_iter()
        .chain(takes_flag.then_some(PgType::Bool))
        .map(typed)
        .collect();
    Some(Arc::new(Catalogued {
        name: CURRENT_SETTING.to_owned(),
        takes,
        result: PgType::Text,
        strict: true,
        answer: Box::new(move |args| {
            let Value::Text(name) = &args[0] else {
                return Ok(Value::Null);
            };
            let settings: Arc<HashMap<String, String>> = match slot.lock() {
                Ok(settings) => Arc::clone(&settings),
                Err(_) => {
                    return Err(EngineError {
                        code: INTERNAL_ERROR,
                        message: "the connection's settings could not be read".to_owned(),
                    });
                }
            };
            match current_setting_value(name, &settings) {
                Some(value) => Ok(Value::Text(value)),
                None if matches!(args.get(1), Some(Value::Bool(true))) => Ok(Value::Null),
                None => Err(EngineError {
                    code: UNDEFINED_OBJECT,
                    message: format!("unrecognized configuration parameter \"{name}\""),
                }),
            }
        }),
    }))
}

/// `current_schemas(implicit)`: the schemas on the search path, `pg_catalog` first when `implicit`, as PostgreSQL answers it.
fn search_path_schemas(args: &[Value]) -> Value {
    let Value::Bool(implicit) = args[0] else {
        return Value::Null;
    };
    let items: Vec<Value> = implicit
        .then_some(PG_CATALOG)
        .into_iter()
        .chain([SCHEMA])
        .map(|schema| Value::Text(schema.to_owned()))
        .collect();
    let Ok(length) = i32::try_from(items.len()) else {
        return Value::Null;
    };
    Value::Array(Box::new(ArrayValue {
        dims: vec![ArrayDim { lower: 1, length }],
        items,
        vector: false,
    }))
}

/// Whether an argument of `pg_type` is one PostgreSQL casts implicitly to `oid`.
fn oid_like(pg_type: &PgType) -> bool {
    *pg_type == PgType::Unknown || naming(*pg_type) == Some(PgType::Oid)
}

/// The catalog function `name`, in `schema` when the call names one other than `pg_catalog`, called over arguments of `args` on a connection with `settings`, as dev computes it; none for a function or argument types the engine refuses.
pub(crate) fn engine_function(
    schema: Option<&str>,
    name: &str,
    args: &[SqlType],
    settings: &SettingsSlot,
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
                answer: Box::new(move |args| Ok(answer(args))),
            }) as Arc<dyn CatalogFunction>)
        };
    match (name, types.as_slice()) {
        ("current_database", []) => function(&[], PgType::Name, true, |_| {
            Value::Text(DATABASE.to_owned())
        }),
        ("current_schema", []) => {
            function(&[], PgType::Name, true, |_| Value::Text(SCHEMA.to_owned()))
        }
        ("session_user", []) => function(&[], PgType::Name, true, |_| {
            Value::Text(BOOTSTRAP_SUPERUSER.to_owned())
        }),
        ("current_schemas", [flag]) if bool_like(flag) => function(
            &[PgType::Bool],
            PgType::Array(&PgType::Name),
            true,
            search_path_schemas,
        ),
        (CURRENT_SETTING, [setting, rest @ ..])
            if text_like(setting) && matches!(rest, [] | [PgType::Bool | PgType::Unknown]) =>
        {
            current_setting(settings, !rest.is_empty())
        }
        ("version", []) => function(&[], PgType::Text, true, |_| {
            Value::Text(VERSION_TEXT.to_owned())
        }),
        ("pg_backend_pid", []) => function(&[], PgType::Int4, true, |_| Value::Int4(BACKEND_PID)),
        ("inet_server_addr", []) => function(&[], PgType::Catalog(CatalogType::Inet), true, |_| {
            server_address()
        }),
        ("pg_my_temp_schema", []) => function(&[], PgType::Oid, true, |_| Value::Oid(0)),
        ("pg_is_other_temp_schema", [arg]) if oid_like(arg) => {
            function(&[PgType::Oid], PgType::Bool, true, |_| Value::Bool(false))
        }
        (_, [arg]) if VISIBLE_IN_PG_CATALOG.contains(&name) && oid_like(arg) => {
            function(&[PgType::Oid], PgType::Bool, true, |_| Value::Bool(true))
        }
        ("pg_encoding_to_char", [arg]) if integer_like(arg) => {
            function(&[PgType::Int4], PgType::Name, true, |args| {
                integer_of(&args[0])
                    .map_or(Value::Null, |code| Value::Text(encoding(code).to_owned()))
            })
        }
        ("pg_get_serial_sequence", [table, column]) if text_like(table) && text_like(column) => {
            function(&[PgType::Text, PgType::Text], PgType::Text, true, |_| {
                Value::Null
            })
        }
        ("pg_get_constraintdef", [constraint, rest @ ..])
            if oid_like(constraint) && matches!(rest, [] | [PgType::Bool | PgType::Unknown]) =>
        {
            let definitions = recorded(&CONSTRAINTS, constraint_definitions);
            let takes: Vec<PgType> = [PgType::Oid]
                .into_iter()
                .chain(rest.iter().map(|_| PgType::Bool))
                .collect();
            catalogued(name.to_owned(), &takes, PgType::Text, move |args| {
                oid_of(&args[0])
                    .and_then(|oid| definitions.get(&oid).cloned())
                    .map_or(Value::Null, Value::Text)
            })
        }
        (
            "pg_get_expr",
            [
                PgType::Catalog(CatalogType::PgNodeTree),
                relation,
                rest @ ..,
            ],
        ) if oid_like(relation) && matches!(rest, [] | [PgType::Bool | PgType::Unknown]) => {
            let takes: Vec<PgType> = [PgType::Catalog(CatalogType::PgNodeTree), PgType::Oid]
                .into_iter()
                .chain(rest.iter().map(|_| PgType::Bool))
                .collect();
            Some(Arc::new(Catalogued {
                name: name.to_owned(),
                takes: takes.into_iter().map(typed).collect(),
                result: PgType::Text,
                strict: true,
                answer: Box::new(|_| {
                    Err(EngineError {
                        code: FEATURE_NOT_SUPPORTED,
                        message: UNREAD_EXPRESSION.to_owned(),
                    })
                }),
            }))
        }
        ("pg_get_partkeydef", [table]) if oid_like(table) => {
            function(&[PgType::Oid], PgType::Text, true, |_| Value::Null)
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
                move |args| {
                    let (Some(table), Some(number)) = (oid_of(&args[0]), integer_of(&args[1]))
                    else {
                        return Value::Null;
                    };
                    descriptions
                        .get(&(table, number))
                        .cloned()
                        .map_or(Value::Null, Value::Text)
                },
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
            catalogued(name.to_owned(), takes, PgType::Text, move |args| {
                let Some(index) = oid_of(&args[0]).and_then(|oid| indexes.get(&oid)) else {
                    return Value::Null;
                };
                let number: i64 = args.get(1).and_then(integer_of).unwrap_or(0);
                let pretty: bool = matches!(args.get(2), Some(Value::Bool(true)));
                Value::Text(index_definition(index, number, pretty))
            })
        }
        _ => None,
    }
}

/// The name of PostgreSQL's encoding numbered `code`, empty for a number it does not use, as PostgreSQL names it.
fn encoding(code: i64) -> &'static str {
    usize::try_from(code)
        .map_or(None, |code: usize| ENCODINGS.get(code))
        .copied()
        .unwrap_or_default()
}

/// The address dev listens on, every client's server address, as an `inet` of one host: written without its mask, and sent as `inet_send` sends it.
fn server_address() -> Value {
    DEV_HOST
        .parse::<std::net::Ipv4Addr>()
        .map_or(Value::Null, |address| {
            let binary: Vec<u8> = [PGSQL_AF_INET, IPV4_HOST_BITS, 0, 4]
                .into_iter()
                .chain(address.octets())
                .collect();
            Value::Catalog(Box::new(CatalogValue {
                text: address.to_string(),
                binary: Some(binary),
            }))
        })
}
