//! What `sqlmetric-engine` answers for dev: the statements it binds, and its rows written as PostgreSQL writes them. A statement it does not bind is refused with 0A000.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};

use futures::stream;
use num_bigint::BigInt;
use pgwire::api::portal::{Format, Portal};
use pgwire::api::results::{FieldFormat, FieldInfo, QueryResponse, Response};
use pgwire::api::{ClientInfo, DEFAULT_NAME, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::data::DataRow;
use sqlmetric_engine::{
    CatalogFunction, CatalogObjects, Domain, EngineError, Interval, Numeric, ObjectKind, PgType,
    Prepared, Relations, SemanticView, Session, SqlType, Statement, Table, Value, Zone, execute,
    fold_constants, prepare, table_from_text, time_zone_setting, type_oid, value_from_text,
    value_text, value_wire,
};
use tokio::sync::mpsc::channel;
use tokio::sync::mpsc::error::SendError;
use tokio::task::{JoinHandle, spawn_blocking};

use crate::dev::_helpers::postgres::engine_functions::{
    engine_function, pg_class_function, visibility_function,
};
use crate::dev::_helpers::postgres::engine_objects::named_objects;
use crate::dev::_helpers::postgres::handlers::DevService;
use crate::dev::_helpers::postgres::information_schema_rows::database_named;
use crate::dev::_helpers::postgres::pg_catalog::{
    ListedView, fixed_rows, listed_views, view_listing,
};
use crate::dev::_helpers::postgres::recorded_catalog::{function_name, recorded_catalog};
use crate::dev::_helpers::postgres::settings::{non_iso_text_style, session_setting};
use crate::dev::_helpers::postgres::transactions::{started_message, transaction_clock};
use crate::dev::_helpers::postgres::wire_text::float_digits;
use crate::dev::constants::{
    BINARY_DATES, BINARY_TIMES, BINARY_TIMESTAMPS, DATETIME_VALUE_OUT_OF_RANGE,
    DEFAULT_FLOAT_DIGITS, FEATURE_NOT_SUPPORTED, INFORMATION_SCHEMA, INFORMATION_SCHEMA_PREFIX,
    NAME_BYTES, NAME_TOO_LONG, NULL_LENGTH, PG_CATALOG, PROTOCOL_VIOLATION, PUBLISHABLE_FUNCTION,
    RECORDED_FUNCTIONS, SCHEMA, SEARCH_PATH_SETTING, SIZE_FUNCTIONS, STREAMED_ROWS, TIME_ZONE,
    TIME_ZONE_METADATA, UNDEFINED_PARAMETER, UTC_ZONES, VARIABLE_TYPE_SIZE, VIEW_LISTINGS,
    VISIBILITY_CATALOGS,
};
use crate::dev::models::{Cancellation, StreamedRows};
use crate::dev::models::{CatalogRelations, RecordedRelation, ViewCatalog};

/// The types the engine computes with, as pgwire names them.
const ENGINE_TYPES: [(Type, PgType); 18] = [
    (Type::BOOL, PgType::Bool),
    (Type::INT2, PgType::Int2),
    (Type::INT4, PgType::Int4),
    (Type::INT8, PgType::Int8),
    (Type::FLOAT4, PgType::Float4),
    (Type::FLOAT8, PgType::Float8),
    (Type::NUMERIC, PgType::Numeric),
    (Type::TEXT, PgType::Text),
    (Type::VARCHAR, PgType::Varchar),
    (Type::BPCHAR, PgType::Bpchar),
    (Type::DATE, PgType::Date),
    (Type::TIME, PgType::Time),
    (Type::TIMESTAMP, PgType::Timestamp),
    (Type::TIMESTAMPTZ, PgType::TimestampTz),
    (Type::INTERVAL, PgType::Interval),
    (Type::NAME, PgType::Name),
    (Type::OID, PgType::Oid),
    (Type::CHAR, PgType::Char),
];

/// The engine's tables of `pg_catalog`, read once from the recorded catalog: each relation whose rows no semantic view decides, with the database's own rows.
static CATALOG_TABLES: OnceLock<HashMap<String, Arc<Table>>> = OnceLock::new();

impl Relations for CatalogRelations {
    fn relation(&self, schema: Option<&str>, name: &str) -> Option<Arc<Table>> {
        let recorded: String = match schema {
            Some(PG_CATALOG) | None if name.contains('.') => return None,
            Some(PG_CATALOG) => name.to_owned(),
            None if self.unqualified => name.to_owned(),
            Some(INFORMATION_SCHEMA) => format!("{INFORMATION_SCHEMA_PREFIX}{name}"),
            _ => return None,
        };
        self.listings.get(&recorded).cloned().or_else(|| {
            CATALOG_TABLES
                .get_or_init(catalog_tables)
                .get(&recorded)
                .cloned()
        })
    }

    fn view(&self, schema: Option<&str>, name: &str) -> Option<Arc<SemanticView>> {
        match schema {
            None | Some(SCHEMA) => self.views.get(name).cloned(),
            _ => None,
        }
    }

    fn function(
        &self,
        schema: Option<&str>,
        name: &str,
        args: &[SqlType],
    ) -> Option<Arc<dyn CatalogFunction>> {
        match (schema, name) {
            (None, _) if name == PUBLISHABLE_FUNCTION || SIZE_FUNCTIONS.contains(&name) => {
                pg_class_function(name, args, self.relation(Some(PG_CATALOG), "pg_class"))
            }
            (None, _)
                if let Some((_, catalog, _)) = VISIBILITY_CATALOGS
                    .iter()
                    .find(|(function, ..)| *function == name) =>
            {
                visibility_function(
                    name,
                    args,
                    [
                        self.relation(Some(PG_CATALOG), catalog),
                        self.relation(Some(PG_CATALOG), "pg_namespace"),
                    ],
                    &self.settings,
                )
            }
            _ => engine_function(schema, name, args, &self.settings),
        }
    }

    fn objects(&self, kind: ObjectKind) -> Option<Arc<dyn CatalogObjects>> {
        if !self.unqualified {
            return None;
        }
        named_objects(kind, &|name| self.relation(Some(PG_CATALOG), name))
            .map(|objects| Arc::new(objects) as Arc<dyn CatalogObjects>)
    }
}

/// The tables of `pg_catalog` the engine reads, by name; none when the recorded catalog cannot be read, so every statement over them is refused.
fn catalog_tables() -> HashMap<String, Arc<Table>> {
    let recorded = match recorded_catalog() {
        Ok(recorded) => recorded,
        Err(_) => return HashMap::new(),
    };
    let mut tables: HashMap<String, Arc<Table>> = HashMap::new();
    for (name, relation) in recorded.iter() {
        if RECORDED_FUNCTIONS.contains(&name.as_str()) {
            continue;
        }
        if let Some(added) = fixed_rows(name, relation) {
            let rows: Vec<Vec<Option<String>>> = [recorded_rows(name, relation), added].concat();
            let table: Table = table_from_text(&relation.columns, &rows, &regproc_text);
            tables.insert(name.clone(), Arc::new(with_domains(table, name, &recorded)));
        }
    }
    tables
}

/// The recorded rows of the relation `name`: an `information_schema` view's naming the database clients connect to, as `database_named` names it.
fn recorded_rows(name: &str, relation: &RecordedRelation) -> Vec<Vec<Option<String>>> {
    match name.starts_with(INFORMATION_SCHEMA_PREFIX) {
        true => database_named(relation),
        false => relation.rows.clone(),
    }
}

/// `table`, the relation `name` read from the recorded catalog `recorded`: an `information_schema` view's columns each typed as the domain `pg_attribute` gives it, such as `cardinal_number`, which the engine holds as its base type and names by the domain.
fn with_domains(
    mut table: Table,
    name: &str,
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Table {
    let Some(view) = name.strip_prefix(INFORMATION_SCHEMA_PREFIX) else {
        return table;
    };
    let domains: HashMap<String, Domain> = column_domains(view, recorded).unwrap_or_default();
    for (column, sql_type) in &mut table.columns {
        if let (Some(sql_type), Some(domain)) = (sql_type.as_mut(), domains.get(column)) {
            sql_type.domain = Some(*domain);
        }
    }
    table
}

/// The domain of each column of the `information_schema` view `view` that has one, by the column's name, from the recorded `pg_class`, `pg_namespace` and `pg_attribute`; none when they lack the view.
fn column_domains(
    view: &str,
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Option<HashMap<String, Domain>> {
    let cell = |relation: &str, column: &str| -> Option<(&RecordedRelation, usize)> {
        let relation: &RecordedRelation = recorded.get(relation)?;
        let index: usize = relation
            .columns
            .iter()
            .position(|(name, _)| name == column)?;
        Some((relation, index))
    };
    let (namespaces, nspname) = cell("pg_namespace", "nspname")?;
    let (_, namespace_oid) = cell("pg_namespace", "oid")?;
    let schema: &String = namespaces
        .rows
        .iter()
        .find(|row| row[nspname].as_deref() == Some(INFORMATION_SCHEMA))?[namespace_oid]
        .as_ref()?;
    let (classes, relname) = cell("pg_class", "relname")?;
    let (_, relnamespace) = cell("pg_class", "relnamespace")?;
    let (_, class_oid) = cell("pg_class", "oid")?;
    let relation_oid: &String = classes.rows.iter().find(|row| {
        row[relname].as_deref() == Some(view) && row[relnamespace].as_ref() == Some(schema)
    })?[class_oid]
        .as_ref()?;
    let (attributes, attrelid) = cell("pg_attribute", "attrelid")?;
    let (_, attname) = cell("pg_attribute", "attname")?;
    let (_, atttypid) = cell("pg_attribute", "atttypid")?;
    Some(
        attributes
            .rows
            .iter()
            .filter(|row| row[attrelid].as_ref() == Some(relation_oid))
            .filter_map(|row| {
                let domain: Domain = Domain::with_oid(row[atttypid].as_deref()?)?;
                Some((row[attname].clone()?, domain))
            })
            .collect(),
    )
}

/// The text a recorded `regproc` of `oid` writes, as `function_name` writes it.
fn regproc_text(oid: u32) -> String {
    function_name(oid.cast_signed())
}

/// `pg_class`, `pg_attribute`, `pg_tables` and `information_schema`'s `tables` and `columns` as the engine reads them: the recorded rows with a row for each of `views`, or for each of their columns, as `listed_views` numbers them and `view_listing` writes them; none when the recorded catalog cannot be read, so every statement over them is refused.
pub(crate) fn engine_listings(
    views: &HashMap<String, Arc<SemanticView>>,
) -> HashMap<String, Arc<Table>> {
    let Ok(recorded) = recorded_catalog() else {
        return HashMap::new();
    };
    let views: Vec<ListedView> = listed_views(
        views
            .iter()
            .map(|(name, view)| (name.clone(), view.columns.clone()))
            .collect(),
    );
    let mut tables: HashMap<String, Arc<Table>> = HashMap::new();
    for name in VIEW_LISTINGS {
        let Some(relation) = recorded.get(name) else {
            continue;
        };
        let Ok(added) = view_listing(name, relation, &views, &recorded) else {
            continue;
        };
        let rows: Vec<Vec<Option<String>>> = [recorded_rows(name, relation), added].concat();
        let table: Table = table_from_text(&relation.columns, &rows, &regproc_text);
        tables.insert(
            name.to_owned(),
            Arc::new(with_domains(table, name, &recorded)),
        );
    }
    tables
}

/// Where the engine finds the relations a query of `client` names: `pg_catalog`'s tables by their name alone unless its `search_path` lists another schema before `pg_catalog`, and the semantic views and view listings of the catalog `client` signed in with, else of `service`.
pub(crate) fn engine_relations(
    client: &(impl ClientInfo + ?Sized),
    service: &DevService,
) -> CatalogRelations {
    let metadata: &HashMap<String, String> = client.metadata();
    let catalog: ViewCatalog = client
        .session_extensions()
        .get::<ViewCatalog>()
        .map_or_else(|| service.catalog.clone(), |own| own.as_ref().clone());
    let explicit: Option<usize> = session_setting(metadata, SEARCH_PATH_SETTING).and_then(|path| {
        path.split(',')
            .map(|schema| schema.trim().trim_matches('"'))
            .position(|schema| schema == PG_CATALOG)
    });
    CatalogRelations {
        unqualified: explicit.is_none_or(|position| position == 0),
        views: catalog.views,
        listings: catalog.listings,
        settings: Arc::new(Mutex::new(Arc::new(metadata.clone()))),
    }
}

/// The settings of `client`'s session the engine reads: its `extra_float_digits`; its `TimeZone`, none when the engine does not know the zone; whether its `DateStyle` and `IntervalStyle` are ISO and `postgres`; and its transaction clock, as `now()` and `statement_timestamp()` answer it.
pub(crate) fn engine_session(client: &(impl ClientInfo + ?Sized)) -> Session {
    metadata_session(client.metadata(), float_digits(client))
}

/// `engine_session` for a Parse message, which starts the statement's clock, and the transaction's outside a transaction block, as PostgreSQL's Parse does, so a literal such as `'now'` it reads is not the previous message's.
pub(crate) fn engine_parse_session(client: &(impl ClientInfo + ?Sized)) -> Session {
    metadata_session(
        &started_message(client.metadata().clone()),
        float_digits(client),
    )
}

/// The engine's session for one request that no connection's settings shape, such as an MCP tool call: PostgreSQL's defaults, with the transaction clock started now.
pub(crate) fn request_session() -> Session {
    metadata_session(&started_message(HashMap::new()), DEFAULT_FLOAT_DIGITS)
}

/// The engine's session for a connection's `metadata` and `extra_float_digits`.
fn metadata_session(metadata: &HashMap<String, String>, extra_float_digits: i8) -> Session {
    let (now, statement_now) = transaction_clock(metadata);
    Session {
        extra_float_digits,
        time_zone: session_zone(metadata),
        iso_styles: non_iso_text_style(metadata).is_none(),
        now,
        statement_now,
    }
}

/// The time zone a connection's `metadata` sets, by its name so `to_char` can write it, else UTC for a name of UTC; none when the engine does not know it.
fn session_zone(metadata: &HashMap<String, String>) -> Option<Zone> {
    let zone: &str = session_setting(metadata, TIME_ZONE_METADATA).unwrap_or(TIME_ZONE);
    time_zone_setting(zone).or_else(|| {
        UTC_ZONES
            .contains(&zone.to_ascii_lowercase().as_str())
            .then_some(Zone::Fixed(0))
    })
}

/// `statement` prepared by the engine in `session` with parameters of the `declared` types, none where the client left one to infer: none when the engine does not bind it, or a declared type is one it does not compute with; PostgreSQL's error when the engine refuses it as PostgreSQL does.
pub(crate) fn engine_prepared(
    statement: &Statement,
    declared: &[Option<Type>],
    session: &Session,
    relations: &CatalogRelations,
) -> PgWireResult<Option<Arc<Prepared>>> {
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
    prepare(statement, &types, session, relations)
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

/// The fields `prepared` answers in `format`, as RowDescription and Describe describe them: each column's PostgreSQL type and type modifier.
pub(crate) fn engine_fields(prepared: &Prepared, format: &Format) -> Vec<FieldInfo> {
    prepared
        .columns
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let info = FieldInfo::new(
                column.name.clone(),
                None,
                None,
                described_type(column.sql_type),
                format.format_for(index),
            )
            .with_type_modifier(column.sql_type.described_typmod());
            match column.sql_type.pg_type {
                PgType::Numeric => info.with_type_size(VARIABLE_TYPE_SIZE),
                _ => info,
            }
        })
        .collect()
}

/// The pgwire type a column of `sql_type` is described as: its oid's built-in type, or for an array of an `information_schema` domain's values the domain's array type, of the base type's array kind.
fn described_type(sql_type: SqlType) -> Type {
    let oid: u32 = sql_type.described_oid();
    let base: Type = Type::from_oid(type_oid(sql_type.pg_type)).unwrap_or(Type::UNKNOWN);
    match (Type::from_oid(oid), sql_type.domain) {
        (Some(known), _) => known,
        (None, Some(domain)) => Type::new(
            format!("_{}", domain.name()),
            oid,
            base.kind().clone(),
            INFORMATION_SCHEMA.to_owned(),
        ),
        (None, None) => Type::UNKNOWN,
    }
}

/// `prepared`'s rows with `parameters` in `session`, each value written in its column's `format` as PostgreSQL writes it, sent as the engine computes them: the engine runs on the blocking pool, since a view's rows wait on the warehouse, at most `STREAMED_ROWS` ahead of the client. An error before the first row refuses the statement; one after it ends the rows, as PostgreSQL's error after some rows does. Dropping the rows, or this future, cancels the engine's work (`Cancellation`).
pub(crate) async fn engine_response(
    prepared: &Prepared,
    parameters: &[Value],
    format: &Format,
    session: &Session,
) -> PgWireResult<Response> {
    let (statement, values, settings) = (prepared.clone(), parameters.to_vec(), *session);
    let cancellation: Cancellation = Cancellation::default();
    let cancelled = Arc::clone(&cancellation.0);
    let (sender, mut rows) = channel::<Result<Vec<Value>, EngineError>>(STREAMED_ROWS);
    let computing: JoinHandle<()> = spawn_blocking(move || {
        let sent = |row: Result<Vec<Value>, EngineError>| match sender.blocking_send(row) {
            Ok(()) => true,
            Err(SendError(_)) => false,
        };
        let mut each = |row: Vec<Value>| sent(Ok(row));
        if let Err(error) = execute(&statement, &values, &settings, (&cancelled, &mut each)) {
            sent(Err(error));
        }
    });
    let first: Option<Result<Vec<Value>, EngineError>> = match rows.recv().await {
        Some(Err(error)) => return Err(refused(error)),
        first => first,
    };
    let fields: Arc<Vec<FieldInfo>> = Arc::new(engine_fields(prepared, format));
    let columns: Vec<(SqlType, bool)> = prepared
        .columns
        .iter()
        .zip(fields.iter())
        .map(|(column, field)| (column.sql_type, field.format() == FieldFormat::Binary))
        .collect();
    let streamed: StreamedRows = StreamedRows {
        first,
        rows,
        computing: Some(computing),
        _cancellation: cancellation,
        columns,
        session: *session,
    };
    Ok(Response::Query(QueryResponse::new(
        fields,
        stream::unfold(streamed, next_data_row),
    )))
}

/// The next row of `streamed` as a DataRow, or the error that ended its rows, or, once they end, the panic of the engine's task; none after that.
async fn next_data_row(
    mut streamed: StreamedRows,
) -> Option<(PgWireResult<DataRow>, StreamedRows)> {
    let next: Option<Result<Vec<Value>, EngineError>> = match streamed.first.take() {
        Some(first) => Some(first),
        None => streamed.rows.recv().await,
    };
    let Some(row) = next else {
        let panicked = streamed.computing.take()?.await.err()?;
        return Some((Err(PgWireError::ApiError(Box::new(panicked))), streamed));
    };
    let written: PgWireResult<DataRow> = row
        .and_then(|row| data_row(&row, &streamed.columns, &streamed.session))
        .map_err(refused);
    Some((written, streamed))
}

/// PostgreSQL's 22008 for a binary parameter of `kind` past the range its receive function takes.
fn out_of_range(kind: &str) -> PgWireError {
    refused(EngineError {
        code: DATETIME_VALUE_OUT_OF_RANGE,
        message: format!("{kind} out of range"),
    })
}

/// `row`'s values as a DataRow, each of its column's type and written in binary where `columns` says so: its length, or -1 for NULL, then its bytes; refused as PostgreSQL refuses a value its type cannot send in binary.
fn data_row(
    row: &[Value],
    columns: &[(SqlType, bool)],
    settings: &Session,
) -> Result<DataRow, EngineError> {
    let mut data: Vec<u8> = Vec::new();
    for (value, (sql_type, binary)) in row.iter().zip(columns) {
        match value_wire(value, *sql_type, *binary, settings)? {
            Some(bytes) => {
                data.extend_from_slice(
                    &i32::try_from(bytes.len()).unwrap_or(i32::MAX).to_be_bytes(),
                );
                data.extend_from_slice(&bytes);
            }
            None => data.extend_from_slice(&NULL_LENGTH.to_be_bytes()),
        }
    }
    let mut written: DataRow = DataRow::default();
    written.data.extend_from_slice(&data);
    written.field_count = i16::try_from(row.len()).unwrap_or(i16::MAX);
    Ok(written)
}

/// `prepared`'s rows for a simple query, which binds no parameters: refused with 42P02, as PostgreSQL refuses it, naming the first parameter `prepared` reads, when it reads one.
pub(crate) async fn engine_simple_response(
    prepared: &Prepared,
    session: &Session,
) -> PgWireResult<Response> {
    if let Some(index) = prepared.first_parameter {
        return Err(refused(EngineError {
            code: UNDEFINED_PARAMETER,
            message: format!("there is no parameter ${}", index + 1),
        }));
    }
    engine_response(prepared, &[], &Format::UnifiedText, session).await
}

/// The rows of a cursor declared on `prepared`'s query in `session`: its parameter and constant-fold errors raised now, as PostgreSQL raises them when it declares the cursor, and an error computing its rows kept for the first `FETCH` to raise, as PostgreSQL meets it only reading them.
pub(crate) async fn engine_cursor_rows(
    prepared: &Prepared,
    session: &Session,
) -> PgWireResult<Response> {
    if let Some(index) = prepared.first_parameter {
        return Err(refused(EngineError {
            code: UNDEFINED_PARAMETER,
            message: format!("there is no parameter ${}", index + 1),
        }));
    }
    fold_constants(prepared, &[], session).map_err(refused)?;
    match engine_response(prepared, &[], &Format::UnifiedText, session).await {
        Ok(rows) => Ok(rows),
        Err(error) => Ok(Response::Query(QueryResponse::new(
            Arc::new(engine_fields(prepared, &Format::UnifiedText)),
            stream::iter([Err(error)]),
        ))),
    }
}

/// The values a portal binds to `prepared`'s parameters, each read as its type in `session` in the format the client wrote it; refused with 08P01, as PostgreSQL refuses a Bind, when it supplies another number of them.
pub(crate) fn engine_parameters<S>(
    portal: &Portal<S>,
    prepared: &Prepared,
    session: &Session,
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
                false => value_from_text(&String::from_utf8_lossy(bytes), *pg_type, session)
                    .map_err(refused),
            },
            _ => Ok(Value::Null),
        })
        .collect()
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
        PgType::Date => {
            let days: i32 = i32::from_be_bytes(fixed(4)?.try_into().unwrap_or_default());
            match BINARY_DATES.contains(&days) || days == i32::MIN || days == i32::MAX {
                true => Ok(Value::Date(days)),
                false => Err(out_of_range("date")),
            }
        }
        PgType::Time => {
            let micros: i64 = i64::from_be_bytes(fixed(8)?.try_into().unwrap_or_default());
            match BINARY_TIMES.contains(&micros) {
                true => Ok(Value::Time(micros)),
                false => Err(out_of_range("time")),
            }
        }
        PgType::Timestamp | PgType::TimestampTz => {
            let micros: i64 = i64::from_be_bytes(fixed(8)?.try_into().unwrap_or_default());
            match BINARY_TIMESTAMPS.contains(&micros) || micros == i64::MIN || micros == i64::MAX {
                true if pg_type == PgType::Timestamp => Ok(Value::Timestamp(micros)),
                true => Ok(Value::TimestampTz(micros)),
                false => Err(out_of_range("timestamp")),
            }
        }
        PgType::Oid => fixed(4)
            .map(|bytes| Value::Oid(u32::from_be_bytes(bytes.try_into().unwrap_or_default()))),
        PgType::Char => fixed(1).map(|bytes| Value::Char(bytes[0])),
        PgType::Name if bytes.len() > NAME_BYTES => Err(refused(EngineError {
            code: NAME_TOO_LONG,
            message: "identifier too long".to_owned(),
        })),
        PgType::Interval => fixed(16).map(|bytes| {
            Value::Interval(Interval {
                micros: i64::from_be_bytes(bytes[..8].try_into().unwrap_or_default()),
                days: i32::from_be_bytes(bytes[8..12].try_into().unwrap_or_default()),
                months: i32::from_be_bytes(bytes[12..].try_into().unwrap_or_default()),
            })
        }),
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
pub(crate) fn refused(error: EngineError) -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        error.code.to_owned(),
        error.message,
    )))
}

/// The refusal of a statement the engine does not answer yet.
pub(crate) fn unanswered() -> PgWireError {
    refused(EngineError {
        code: FEATURE_NOT_SUPPORTED,
        message: "sqlmetric dev does not answer this statement yet".to_owned(),
    })
}

/// `values` as the query log records a statement's parameters: each as its text in `session`, NULL as none.
pub(crate) fn parameter_texts(values: &[Value], session: &Session) -> Vec<Option<String>> {
    values
        .iter()
        .map(|value| value_text(value, session))
        .collect()
}
