//! `Cursors`: answers `DECLARE`, `FETCH` and `CLOSE`, keeping each cursor as a portal of its connection that reads forward only. Adapted from datafusion-postgres 0.19's cursor hook.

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
use pgwire::api::results::{Response, Tag};
use pgwire::api::stmt::StoredStatement;
use pgwire::api::store::{MemPortalStore, PortalStore};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::types::format::FormatOptions;

use crate::dev::_helpers::postgres::hooks::{HookClient, Prepared, QueryHook};
use crate::dev::_helpers::postgres::settings::run_with_settings;
use crate::dev::constants::{
    CURSOR_DOES_NOT_EXIST, CURSOR_SCANS_FORWARD, FEATURE_NOT_SUPPORTED, INTERNAL_ERROR,
    SYNTAX_ERROR,
};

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
    let Some(store) = client.portals() else {
        return Some(Err(PgWireError::ApiError(
            "the connection keeps no portals a cursor can be kept in".into(),
        )));
    };
    match statement {
        Statement::Declare { stmts } => {
            Some(declare(store, stmts, session_context, client.metadata()).await)
        }
        Statement::Fetch {
            name, direction, ..
        } => Some(fetch(store, name, direction).await),
        Statement::Close { cursor } => Some(Ok(close(store, cursor))),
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
        let stored: Arc<StoredStatement<Prepared>> = Arc::new(StoredStatement::new(
            name.value.clone(),
            (query.to_string(), None, None),
            Vec::new(),
        ));
        let portal: Portal<Prepared> = Portal::new_cursor(name.value.clone(), stored);
        portal.start(rows).await;
        store.put_portal(Arc::new(portal));
    }
    Ok(Response::Execution(Tag::new("DECLARE CURSOR")))
}

/// The next rows of the cursor `name`, as many as `direction` asks for; a cursor reads forward only, as a missing one is PostgreSQL's 34000 and one opened on an empty query its XX000. A count of 0, which PostgreSQL answers with the cursor's current row, is refused, since the portal keeps none and would read every row left.
async fn fetch(
    store: &MemPortalStore<Prepared>,
    name: &Ident,
    direction: &FetchDirection,
) -> PgWireResult<Response> {
    let rows: usize = match direction {
        FetchDirection::Next | FetchDirection::Forward { limit: None } => 1,
        FetchDirection::Forward { limit: Some(count) } | FetchDirection::Count { limit: count } => {
            match &count.value {
                Value::Number(count, _) => count.parse::<usize>().map_err(|_| {
                    error(SYNTAX_ERROR, format!("FETCH count {count} is out of range"))
                })?,
                other => {
                    return Err(error(
                        SYNTAX_ERROR,
                        format!("syntax error at or near \"{other}\""),
                    ));
                }
            }
        }
        FetchDirection::ForwardAll | FetchDirection::All => 0,
        FetchDirection::Prior
        | FetchDirection::Backward { .. }
        | FetchDirection::BackwardAll
        | FetchDirection::First
        | FetchDirection::Last
        | FetchDirection::Absolute { .. }
        | FetchDirection::Relative { .. } => {
            return Err(error(
                CURSOR_SCANS_FORWARD,
                "cursor can only scan forward".to_owned(),
            ));
        }
    };
    let Some(entry) = store.get_portal(&name.value) else {
        return Err(error(
            CURSOR_DOES_NOT_EXIST,
            format!("cursor \"{}\" does not exist", name.value),
        ));
    };
    let Some(portal) = entry.value() else {
        return Err(error(
            INTERNAL_ERROR,
            "unsupported portal strategy".to_owned(),
        ));
    };
    if rows == 0 && !matches!(direction, FetchDirection::ForwardAll | FetchDirection::All) {
        return Err(error(
            FEATURE_NOT_SUPPORTED,
            "sqlmetric dev keeps no current row of a cursor, so FETCH 0, which reads it again, is refused"
                .to_owned(),
        ));
    }
    Ok(Response::Query(portal.fetch(rows).await?.response))
}

/// Closes `cursor`, or every cursor.
fn close(store: &MemPortalStore<Prepared>, cursor: &CloseCursor) -> Response {
    match cursor {
        CloseCursor::All => store.clear_portals(),
        CloseCursor::Specific { name } => {
            store.rm_portal(&name.value);
        }
    }
    Response::Execution(Tag::new("CLOSE CURSOR"))
}

#[async_trait]
impl QueryHook for Cursors {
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
