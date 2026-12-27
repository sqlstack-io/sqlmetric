//! The catalog functions dev computes for the engine, each answering as PostgreSQL 17 answers it, typed as PostgreSQL 17 types it: the session's database, schema, user, search path, settings and backend, the address dev listens on, the server's version, an encoding's name, a role's name, a type's name, privileges every client holds, relation sizes of 0, whether a publication may hold a relation, an expression tree's text, which dev does not deparse, a recorded column's description and index's definition, a function's result and arguments, a quoted identifier, and `information_schema`'s helpers that read a type's precision, scale and seconds' places from its modifier.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use sqlmetric_engine::values::models::{ArrayDim, ArrayValue, CatalogType, CatalogValue};
use sqlmetric_engine::{CatalogFunction, EngineError, PgType, SqlType, Table, Value};

use crate::dev::_helpers::postgres::catalog_functions::{
    column_descriptions, constraint_definitions, datetime_precision, index_definition,
    index_definitions, numeric_precision, numeric_scale, object_descriptions, role_name,
    size_pretty,
};
use crate::dev::_helpers::postgres::engine_objects::publishable_relations;
use crate::dev::_helpers::postgres::function_signatures::{Signatures, recorded_signatures};
use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::settings::current_setting_value;
use crate::dev::_helpers::postgres::signatures::{quote_identifier, written_type};
use crate::dev::constants::{
    BACKEND_PID, BOOTSTRAP_SUPERUSER, CATALOG_FUNCTION_CALLS, COLLATION_VISIBILITY,
    CURRENT_SETTING, DATABASE, DATETIME_PRECISION_FUNCTION, DESCRIBED_CATALOGS, DEV_HOST,
    ENCODINGS, FEATURE_NOT_SUPPORTED, FIRST_NORMAL_OID, FUNCTION_ARGUMENTS, FUNCTION_RESULT,
    INFORMATION_SCHEMA, INTERNAL_ERROR, IPV4_HOST_BITS, NUMERIC_PRECISION_FUNCTION,
    NUMERIC_SCALE_FUNCTION, PG_CATALOG, PGSQL_AF_INET, PRIVILEGE_FUNCTIONS, PUBLISHABLE_FUNCTION,
    SCHEMA, SEARCH_PATH_SETTING, SIZE_FUNCTIONS, SQL_FUNCTION_CALLS, TEMPORARY_SCHEMA_PREFIX,
    UNDEFINED_OBJECT, UNKNOWN_CATALOG_SIZE, UNREAD_EXPRESSION, USABLE_COLLATION_ENCODINGS,
    USER_SCHEMA_ENTRY, VERSION_TEXT, VISIBILITY_CATALOGS, ZERO_SIZE_FUNCTIONS,
};
use crate::dev::models::IndexColumns;
use crate::dev::types::SettingsSlot;

/// Each recorded index's columns, by its oid, read once; none when the recorded catalog cannot be read.
static INDEXES: OnceLock<BTreeMap<i64, IndexColumns>> = OnceLock::new();

/// Each recorded column's description, by its table's oid and its number, read once; none when the recorded catalog cannot be read.
static DESCRIPTIONS: OnceLock<BTreeMap<(i64, i64), String>> = OnceLock::new();

/// Each recorded whole object's description, by its oid and its catalog's oid, read once; none when the recorded catalog cannot be read.
static OBJECT_DESCRIPTIONS: OnceLock<BTreeMap<(i64, i64), String>> = OnceLock::new();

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
    calls: u32,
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

    fn calls(&self) -> u32 {
        self.calls
    }
}

/// `pg_type` with no type modifier.
fn typed(pg_type: PgType) -> SqlType {
    SqlType {
        pg_type,
        typmod: -1,
        domain: None,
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
        calls: CATALOG_FUNCTION_CALLS,
        name,
        takes: takes.iter().copied().map(typed).collect(),
        result,
        strict: true,
        answer: Box::new(move |args| Ok(answer(args))),
    }))
}

/// A strict catalog function named `name`, taking `takes` and answering a description with `answer`, costed as PostgreSQL 17 costs its SQL functions `col_description` and `obj_description`.
fn described(
    name: String,
    takes: &[PgType],
    answer: impl Fn(&[Value]) -> Value + Send + Sync + 'static,
) -> Option<Arc<dyn CatalogFunction>> {
    Some(Arc::new(Catalogued {
        calls: SQL_FUNCTION_CALLS,
        name,
        takes: takes.iter().copied().map(typed).collect(),
        result: PgType::Text,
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
        calls: CATALOG_FUNCTION_CALLS,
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

/// `name(regclass)`, a function of dev's `pg_class` as `publishable_relations` reads it, over arguments of `args`: `pg_relation_is_publishable`, whether a publication may hold the relation, and `pg_table_size`, `pg_relation_size` and `pg_total_relation_size`, 0 for a relation of dev's own, which stores no rows, refused for a catalog relation, whose size dev does not know; each NULL for an oid of no relation. None for another name or arguments, or when `pg_class` cannot be read.
pub(crate) fn pg_class_function(
    name: &str,
    args: &[SqlType],
    pg_class: Option<Arc<Table>>,
) -> Option<Arc<dyn CatalogFunction>> {
    let [arg] = args else {
        return None;
    };
    if !oid_like(&arg.pg_type) {
        return None;
    }
    let publishable: HashMap<u32, bool> = publishable_relations(pg_class?.as_ref())?;
    let (result, answer): (PgType, Answer) = match name {
        PUBLISHABLE_FUNCTION => (
            PgType::Bool,
            Box::new(move |args| {
                Ok(relation_oid(&args[0])
                    .and_then(|oid| publishable.get(&oid))
                    .map_or(Value::Null, |each| Value::Bool(*each)))
            }),
        ),
        _ if SIZE_FUNCTIONS.contains(&name) => (
            PgType::Int8,
            Box::new(move |args| match relation_oid(&args[0]) {
                Some(oid) if !publishable.contains_key(&oid) => Ok(Value::Null),
                Some(oid) if oid < FIRST_NORMAL_OID => Err(EngineError {
                    code: FEATURE_NOT_SUPPORTED,
                    message: UNKNOWN_CATALOG_SIZE.to_owned(),
                }),
                Some(_) => Ok(Value::Int8(0)),
                None => Ok(Value::Null),
            }),
        ),
        _ => return None,
    };
    Some(Arc::new(Catalogued {
        calls: CATALOG_FUNCTION_CALLS,
        name: name.to_owned(),
        takes: vec![typed(PgType::Catalog(CatalogType::RegClass))],
        result,
        strict: true,
        answer,
    }))
}

/// The objects of one catalog the `pg_*_is_visible` functions read: each object's namespace and the key the search path finds it by, none for a collation of another encoding, which it never finds; the namespaces holding each key; and each namespace's oid by its name.
struct Visibility {
    objects: HashMap<u32, (u32, Option<String>)>,
    holders: HashMap<String, Vec<u32>>,
    namespaces: HashMap<String, u32>,
}

/// `name(oid)`, one of `VISIBILITY_CATALOGS`, over arguments of `args`, as PostgreSQL 17 answers it from `catalogs`, the function's catalog and `pg_namespace`, and the search path the connection's `settings` hold: NULL for an oid of no object, true when the first schema of the search path, `pg_catalog` first unless it names it, that holds an object of the same key holds this one, false otherwise. None for another name or arguments, or when a catalog cannot be read.
pub(crate) fn visibility_function(
    name: &str,
    args: &[SqlType],
    catalogs: [Option<Arc<Table>>; 2],
    settings: &SettingsSlot,
) -> Option<Arc<dyn CatalogFunction>> {
    let [arg] = args else {
        return None;
    };
    let (_, _, columns) = VISIBILITY_CATALOGS
        .iter()
        .find(|(function, ..)| *function == name)?;
    if !oid_like(&arg.pg_type) {
        return None;
    }
    let [catalog, namespaces] = catalogs;
    let visibility: Visibility = visibility(
        catalog?.as_ref(),
        namespaces?.as_ref(),
        (*columns, name == COLLATION_VISIBILITY),
    )?;
    let slot: SettingsSlot = Arc::clone(settings);
    Some(Arc::new(Catalogued {
        calls: CATALOG_FUNCTION_CALLS,
        name: name.to_owned(),
        takes: vec![typed(PgType::Oid)],
        result: PgType::Bool,
        strict: true,
        answer: Box::new(move |args| {
            let Some((namespace, key)) =
                relation_oid(&args[0]).and_then(|oid| visibility.objects.get(&oid))
            else {
                return Ok(Value::Null);
            };
            let Some(key) = key else {
                return Ok(Value::Bool(false));
            };
            let path: Vec<u32> = search_path(&slot, &visibility.namespaces)?;
            let holders: &[u32] = visibility.holders.get(key).map_or(&[], Vec::as_slice);
            let found: Option<&u32> = path.iter().find(|each| holders.contains(each));
            Ok(Value::Bool(found == Some(namespace)))
        }),
    }))
}

/// The objects of `catalog` as `Visibility` holds them, read by `columns`, its name, namespace and distinguishing columns, the third an encoding when `collation`.
fn visibility(
    catalog: &Table,
    namespaces: &Table,
    (columns, collation): ([&str; 3], bool),
) -> Option<Visibility> {
    let [name, namespace, extra] = columns.map(|each| column(catalog, each));
    let (name, namespace, extra) = (name?, namespace?, extra?);
    let mut objects: HashMap<u32, (u32, Option<String>)> = HashMap::new();
    let mut holders: HashMap<String, Vec<u32>> = HashMap::new();
    let oid: usize = column(catalog, "oid")?;
    for row in &catalog.rows {
        let (Value::Oid(oid), Value::Oid(owner)) = (&row[oid], &row[namespace]) else {
            continue;
        };
        let usable: bool = !collation
            || matches!(row[extra], Value::Int4(encoding) if USABLE_COLLATION_ENCODINGS.contains(&encoding));
        let key: Option<String> = usable.then(|| format!("{:?}/{:?}", row[name], row[extra]));
        if let Some(key) = &key {
            holders.entry(key.clone()).or_default().push(*owner);
        }
        objects.insert(*oid, (*owner, key));
    }
    let (oid, name) = (column(namespaces, "oid")?, column(namespaces, "nspname")?);
    let namespaces: HashMap<String, u32> = namespaces
        .rows
        .iter()
        .filter_map(|row| match (&row[oid], &row[name]) {
            (Value::Oid(oid), Value::Text(name)) => Some((name.clone(), *oid)),
            _ => None,
        })
        .collect();
    Some(Visibility {
        objects,
        holders,
        namespaces,
    })
}

/// The position of the column `name` in `table`.
fn column(table: &Table, name: &str) -> Option<usize> {
    table.columns.iter().position(|(each, _)| each == name)
}

/// The namespaces the connection's search path in `slot` searches, in order, each of `namespaces`: `pg_catalog` first unless the path names it, then each schema it names that exists, `$user` naming the session user's, `BOOTSTRAP_SUPERUSER`; a temporary schema holds no object in dev, so it is left out.
fn search_path(
    slot: &SettingsSlot,
    namespaces: &HashMap<String, u32>,
) -> Result<Vec<u32>, EngineError> {
    let settings: Arc<HashMap<String, String>> = match slot.lock() {
        Ok(settings) => Arc::clone(&settings),
        Err(_) => {
            return Err(EngineError {
                code: INTERNAL_ERROR,
                message: "the connection's settings could not be read".to_owned(),
            });
        }
    };
    let written: String = current_setting_value(SEARCH_PATH_SETTING, &settings).unwrap_or_default();
    let names: Vec<String> = path_names(&written);
    let mut path: Vec<u32> = Vec::new();
    if !names.iter().any(|each| each == PG_CATALOG) {
        path.extend(namespaces.get(PG_CATALOG));
    }
    for each in &names {
        let schema: &str = match each.as_str() {
            USER_SCHEMA_ENTRY => BOOTSTRAP_SUPERUSER,
            other => other,
        };
        if schema.starts_with(TEMPORARY_SCHEMA_PREFIX) {
            continue;
        }
        path.extend(namespaces.get(schema));
    }
    Ok(path)
}

/// The schema names a `search_path` value lists, as PostgreSQL reads them: separated by commas, a double-quoted name kept as written with `""` read as `"`, any other folded to lower case.
fn path_names(written: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut current: String = String::new();
    let mut quoted: bool = false;
    let mut chars = written.chars().peekable();
    while let Some(each) = chars.next() {
        match (each, quoted) {
            ('"', true) if chars.peek() == Some(&'"') => {
                current.push('"');
                chars.next();
            }
            ('"', _) => quoted = !quoted,
            (',', false) => names.push(std::mem::take(&mut current)),
            (other, true) => current.push(other),
            (other, false) if !other.is_whitespace() => current.extend(other.to_lowercase()),
            _ => {}
        }
    }
    names.push(current);
    names.retain(|each| !each.is_empty());
    names
}

/// A `regclass` argument's oid, which its binary form holds.
fn relation_oid(value: &Value) -> Option<u32> {
    match value {
        Value::Oid(oid) => Some(*oid),
        Value::Catalog(catalog) => catalog
            .binary
            .as_deref()
            .filter(|bytes| bytes.len() == size_of::<u32>())
            .and_then(<[u8]>::first_chunk::<4>)
            .map(|bytes| u32::from_be_bytes(*bytes)),
        _ => None,
    }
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
                calls: CATALOG_FUNCTION_CALLS,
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
                calls: CATALOG_FUNCTION_CALLS,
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
        (FUNCTION_RESULT | FUNCTION_ARGUMENTS, [oid]) if oid_like(oid) => {
            let Ok(signatures) = recorded_signatures() else {
                return None;
            };
            let signatures: &'static Signatures = signatures;
            let result: bool = name == FUNCTION_RESULT;
            catalogued(name.to_owned(), &[PgType::Oid], PgType::Text, move |args| {
                oid_of(&args[0])
                    .and_then(|oid| signatures.get(&oid))
                    .and_then(|(returns, arguments)| match result {
                        true => returns.clone(),
                        false => Some(arguments.clone()),
                    })
                    .map_or(Value::Null, Value::Text)
            })
        }
        ("pg_get_partkeydef" | "pg_get_statisticsobjdef_columns", [table]) if oid_like(table) => {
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
            described(name.to_owned(), &[PgType::Oid, PgType::Int4], move |args| {
                let (Some(table), Some(number)) = (oid_of(&args[0]), integer_of(&args[1])) else {
                    return Value::Null;
                };
                descriptions
                    .get(&(table, number))
                    .cloned()
                    .map_or(Value::Null, Value::Text)
            })
        }
        ("pg_size_pretty", [PgType::Int8]) => {
            function(&[PgType::Int8], PgType::Text, true, |args| match &args[0] {
                Value::Int8(size) => Value::Text(size_pretty(*size)),
                _ => Value::Null,
            })
        }
        ("obj_description", [object, catalog]) if oid_like(object) && text_like(catalog) => {
            let descriptions = recorded(&OBJECT_DESCRIPTIONS, object_descriptions);
            described(name.to_owned(), &[PgType::Oid, PgType::Name], move |args| {
                let (Some(object), Value::Text(catalog)) = (oid_of(&args[0]), &args[1]) else {
                    return Value::Null;
                };
                DESCRIBED_CATALOGS
                    .iter()
                    .find(|(named, _)| *named == catalog)
                    .and_then(|(_, class)| descriptions.get(&(object, *class)))
                    .cloned()
                    .map_or(Value::Null, Value::Text)
            })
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
