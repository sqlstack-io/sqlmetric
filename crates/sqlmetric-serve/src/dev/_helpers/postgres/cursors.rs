//! `Cursors`: answers `DECLARE`, `FETCH` and `CLOSE`, keeping each cursor as a portal of its connection that reads forward only, over DataFusion's rows or, for a query the engine answers, the engine's (`declare_engine_cursor`). Adapted from datafusion-postgres 0.19's cursor hook.

use std::collections::HashMap;
use std::sync::Arc;

use crate::dev::_helpers::postgres::numeric_encoder::encoded_frame;
use async_trait::async_trait;
use datafusion::common::{DFSchema, ParamValues};
use datafusion::logical_expr::{EmptyRelation, LogicalPlan};
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::{
    CloseCursor, Declare, DeclareType, FetchDirection, Ident, Statement, Value,
};
use pgwire::api::ClientInfo;
use pgwire::api::portal::{Format, Portal};
use pgwire::api::results::{QueryResponse, Response, Tag};
use pgwire::api::stmt::StoredStatement;
use pgwire::api::store::{MemPortalStore, PortalStore};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::{FetchRows, SessionStatement};

use crate::dev::_helpers::postgres::hooks::{HookClient, Prepared, QueryHook};
use crate::dev::_helpers::postgres::settings::run_with_settings;
use crate::dev::constants::{
    CURSOR_DOES_NOT_EXIST, CURSOR_SCANS_FORWARD, FEATURE_NOT_SUPPORTED, INTERNAL_ERROR,
    SYNTAX_ERROR,
};
use crate::dev::types::SettingsSlot;

/// Answers the cursor statements.
#[derive(Debug)]
pub(crate) struct Cursors;

/// PostgreSQL's error with `code` and `message`.
fn error(code: &str, message: String) -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        code.to_owned(),
        message,
    )))
}

/// The answer to `statement` on `client`, when it is a cursor statement.
async fn answer(
    statement: &Statement,
    session_context: &SessionContext,
    client: &dyn HookClient,
) -> Option<PgWireResult<Response>> {
    if !matches!(
        statement,
        Statement::Declare { .. } | Statement::Fetch { .. } | Statement::Close { .. }
    ) {
        return None;
    }
    let store: &MemPortalStore<Prepared> = match portals(client) {
        Ok(store) => store,
        Err(failure) => return Some(Err(failure)),
    };
    match statement {
        Statement::Declare { stmts } => {
            Some(declare(store, stmts, session_context, client.metadata()).await)
        }
        Statement::Fetch {
            name, direction, ..
        } => Some(fetch(store, name, direction).await),
        Statement::Close { cursor } => Some(close(
            store,
            match cursor {
                CloseCursor::All => None,
                CloseCursor::Specific { name } => Some(cursor_name(name)),
            }
            .as_deref(),
        )),
        _ => None,
    }
}

/// Opens a cursor for each of `declarations`, its query planned in `session_context` and run with the connection's `settings`.
async fn declare(
    store: &MemPortalStore<Prepared>,
    declarations: &[Declare],
    session_context: &SessionContext,
    settings: &HashMap<String, String>,
) -> PgWireResult<Response> {
    for declaration in declarations {
        if declaration.declare_type != Some(DeclareType::Cursor) {
            return Err(error(
                SYNTAX_ERROR,
                format!("unsupported DECLARE type: {:?}", declaration.declare_type),
            ));
        }
        let Some(name) = declaration.names.first() else {
            return Err(error(SYNTAX_ERROR, "cursor name is required".to_owned()));
        };
        let Some(query) = &declaration.for_query else {
            return Err(error(
                SYNTAX_ERROR,
                "DECLARE CURSOR requires a FOR query".to_owned(),
            ));
        };
        let frame = run_with_settings(session_context, &Statement::Query(query.clone()), settings)
            .await
            .map_err(|failure| PgWireError::ApiError(Box::new(failure)))?;
        let options: Arc<FormatOptions> = Arc::new(FormatOptions::from_client_metadata(settings));
        let rows = encoded_frame(frame, &Format::UnifiedText, Some(options)).await?;
        open(store, &cursor_name(name), query.to_string(), rows).await;
    }
    Ok(Response::Execution(Tag::new("DECLARE CURSOR")))
}

/// The next rows of the cursor `name`, as many as `direction`, as the fallback's parser read it, asks for (`fetch_named`).
async fn fetch(
    store: &MemPortalStore<Prepared>,
    name: &Ident,
    direction: &FetchDirection,
) -> PgWireResult<Response> {
    let rows: FetchRows = match direction {
        FetchDirection::Next | FetchDirection::Forward { limit: None } => FetchRows::Forward(1),
        FetchDirection::Forward { limit: Some(count) } | FetchDirection::Count { limit: count } => {
            match &count.value {
                Value::Number(count, _) => {
                    FetchRows::Forward(count.parse::<i64>().map_err(|_| {
                        error(SYNTAX_ERROR, format!("FETCH count {count} is out of range"))
                    })?)
                }
                other => {
                    return Err(error(
                        SYNTAX_ERROR,
                        format!("syntax error at or near \"{other}\""),
                    ));
                }
            }
        }
        FetchDirection::ForwardAll | FetchDirection::All => FetchRows::All,
        FetchDirection::Prior
        | FetchDirection::Backward { .. }
        | FetchDirection::BackwardAll
        | FetchDirection::First
        | FetchDirection::Last
        | FetchDirection::Absolute { .. }
        | FetchDirection::Relative { .. } => FetchRows::Moving,
    };
    fetch_named(store, &cursor_name(name), rows).await
}

/// The next rows of the cursor `name`, as many as `rows` asks for; a cursor reads forward only, as a missing one is PostgreSQL's 34000 and one opened on an empty query its XX000. A count of 0, which PostgreSQL answers with the cursor's current row, is refused once the cursor is found, since the portal keeps none and would read every row left.
async fn fetch_named(
    store: &MemPortalStore<Prepared>,
    name: &str,
    rows: FetchRows,
) -> PgWireResult<Response> {
    let count: Option<usize> = match rows {
        FetchRows::All => Some(0),
        FetchRows::Forward(0) => None,
        FetchRows::Forward(count) => match usize::try_from(count) {
            Ok(count) => Some(count),
            Err(_) => return Err(backward()),
        },
        FetchRows::Moving => return Err(backward()),
    };
    let Some(entry) = store.get_portal(name) else {
        return Err(error(
            CURSOR_DOES_NOT_EXIST,
            format!("cursor \"{name}\" does not exist"),
        ));
    };
    let Some(portal) = entry.value() else {
        return Err(error(
            INTERNAL_ERROR,
            "unsupported portal strategy".to_owned(),
        ));
    };
    let Some(count) = count else {
        return Err(error(
            FEATURE_NOT_SUPPORTED,
            "sqlmetric dev keeps no current row of a cursor, so FETCH 0, which reads it again, is refused"
                .to_owned(),
        ));
    };
    Ok(Response::Query(portal.fetch(count).await?.response))
}

/// The error for a `FETCH` that moves other than forward.
fn backward() -> PgWireError {
    error(
        CURSOR_SCANS_FORWARD,
        "cursor can only scan forward".to_owned(),
    )
}

/// A cursor's name, as the fallback's parser read it, as PostgreSQL keeps it: in lower case unless it was quoted.
fn cursor_name(name: &Ident) -> String {
    match name.quote_style {
        None => name.value.to_lowercase(),
        Some(_) => name.value.clone(),
    }
}

/// Closes the cursor `name`, or every cursor when it is none, tagged as PostgreSQL 17 tags each; a missing cursor is its 34000.
fn close(store: &MemPortalStore<Prepared>, name: Option<&str>) -> PgWireResult<Response> {
    let Some(name) = name else {
        store.clear_portals();
        return Ok(Response::Execution(Tag::new("CLOSE CURSOR ALL")));
    };
    if store.get_portal(name).is_none() {
        return Err(error(
            CURSOR_DOES_NOT_EXIST,
            format!("cursor \"{name}\" does not exist"),
        ));
    }
    store.rm_portal(name);
    Ok(Response::Execution(Tag::new("CLOSE CURSOR")))
}

/// Opens the cursor `name` on `rows`, the engine's answer to its query, written as `text`, on `client`'s connection.
pub(crate) async fn declare_engine_cursor(
    client: &dyn HookClient,
    name: &str,
    text: &str,
    rows: Response,
) -> PgWireResult<Response> {
    let store: &MemPortalStore<Prepared> = portals(client)?;
    let Response::Query(rows) = rows else {
        return Err(PgWireError::ApiError(
            "the engine answered a cursor's query without rows".into(),
        ));
    };
    open(store, name, text.to_owned(), rows).await;
    Ok(Response::Execution(Tag::new("DECLARE CURSOR")))
}

/// Keeps `rows`, the answer to the query `text`, as the cursor `name` of `store`.
async fn open(store: &MemPortalStore<Prepared>, name: &str, text: String, rows: QueryResponse) {
    let stored: Arc<StoredStatement<Prepared>> = Arc::new(StoredStatement::new(
        name.to_owned(),
        Prepared {
            sql: text,
            fallback: None,
            engine: None,
            session: None,
            settings: SettingsSlot::default(),
        },
        Vec::new(),
    ));
    let portal: Portal<Prepared> = Portal::new_cursor(name.to_owned(), stored);
    portal.start(rows).await;
    store.put_portal(Arc::new(portal));
}

/// The portals of `client`'s connection, which its cursors are kept in.
fn portals(client: &dyn HookClient) -> PgWireResult<&MemPortalStore<Prepared>> {
    client.portals().ok_or_else(|| {
        PgWireError::ApiError("the connection keeps no portals a cursor can be kept in".into())
    })
}

#[async_trait]
impl QueryHook for Cursors {
    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        _sql: &str,
        _params: Option<&ParamValues>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let store = || portals(&*client);
        match statement {
            SessionStatement::Fetch { name, rows } => Some(match store() {
                Ok(store) => fetch_named(store, name, *rows).await,
                Err(failure) => Err(failure),
            }),
            SessionStatement::Close { name } => {
                Some(store().and_then(|store| close(store, name.as_deref())))
            }
            _ => None,
        }
    }

    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        answer(statement, session_context, &*client).await
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        _client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        matches!(
            statement,
            Statement::Declare { .. } | Statement::Fetch { .. } | Statement::Close { .. }
        )
        .then(|| {
            Ok(LogicalPlan::EmptyRelation(EmptyRelation {
                produce_one_row: false,
                schema: Arc::new(DFSchema::empty()),
            }))
        })
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        _params: &ParamValues,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        answer(statement, session_context, &*client).await
    }
}
