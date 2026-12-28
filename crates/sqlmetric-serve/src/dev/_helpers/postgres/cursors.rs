//! `Cursors`: answers `DECLARE`, `FETCH`, `CLOSE`, `DEALLOCATE` and `DISCARD`, keeping each cursor as a portal of its connection that reads forward only, over the engine's rows (`declare_engine_cursor`). `DISCARD ALL` runs as in PostgreSQL 17: it closes every cursor, deallocates every statement the connection prepared by name and resets every setting (`reset_all`), and inside a transaction block, explicit or the implicit one of a simple query of several statements, or after another statement of the same extended-protocol pipeline, it fails with 25001. Adapted from datafusion-postgres 0.19's cursor hook.

use std::sync::Arc;

use async_trait::async_trait;
use pgwire::api::portal::Portal;
use pgwire::api::results::{QueryResponse, Response, Tag};
use pgwire::api::stmt::StoredStatement;
use pgwire::api::store::{MemPortalStore, PortalStore};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use sqlmetric_engine::{FetchRows, SessionStatement};

use crate::dev::_helpers::postgres::hooks::{HookClient, Prepared, QueryHook};
use crate::dev::_helpers::postgres::setting_frames;
use crate::dev::_helpers::postgres::settings::{report_changes, reported_settings, reset_all};
use crate::dev::constants::{
    ACTIVE_SQL_TRANSACTION, CURSOR_DOES_NOT_EXIST, CURSOR_SCANS_FORWARD, DEALLOCATE_ALL_TAG,
    DEALLOCATE_TAG, DISCARD_ALL_IN_BLOCK, DISCARD_ALL_IN_PIPELINE, DISCARD_ALL_TAG,
    DISCARD_ALL_TARGET, FEATURE_NOT_SUPPORTED, INTERNAL_ERROR, INVALID_SQL_STATEMENT_NAME,
    PIPELINING_METADATA, STATEMENT_NAME_END, STATEMENT_NAMES_METADATA,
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
            engine: None,
            session: None,
            settings: SettingsSlot::default(),
            cursor: rows.row_schema().as_ref().clone(),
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

/// `DEALLOCATE name`, dropping the prepared statement `name` from `store`, PostgreSQL's 26000 when it has none; or, for `DEALLOCATE ALL`, when `name` is none, each of `noted`, the statements the connection prepared by name, as `TimedStatements` notes them.
fn deallocated(
    store: &MemPortalStore<Prepared>,
    name: Option<&str>,
    noted: Option<String>,
) -> PgWireResult<Response> {
    let names: Vec<String> = match name {
        Some(name) => vec![name.to_owned()],
        None => noted
            .unwrap_or_default()
            .split_terminator(STATEMENT_NAME_END)
            .map(str::to_owned)
            .collect(),
    };
    if let Some(name) = name
        && store.get_statement(name).is_none()
    {
        return Err(error(
            INVALID_SQL_STATEMENT_NAME,
            format!("prepared statement \"{name}\" does not exist"),
        ));
    }
    for name in &names {
        store.rm_statement(name);
    }
    Ok(Response::Execution(Tag::new(match name {
        Some(_) => DEALLOCATE_TAG,
        None => DEALLOCATE_ALL_TAG,
    })))
}

/// `names`, the statements a connection prepared by name as `TimedStatements` notes them, with `name` noted too, once.
pub(crate) fn noted_statement(names: Option<&String>, name: &str) -> String {
    let mut noted: String = names.cloned().unwrap_or_default();
    if !noted
        .split_terminator(STATEMENT_NAME_END)
        .any(|known| known == name)
    {
        noted.push_str(name);
        noted.push(STATEMENT_NAME_END);
    }
    noted
}

/// `names`, as `noted_statement` notes them, without `name`.
pub(crate) fn unnoted_statement(names: &str, name: &str) -> String {
    let mut left: String = String::with_capacity(names.len());
    for known in names
        .split_terminator(STATEMENT_NAME_END)
        .filter(|known| *known != name)
    {
        left.push_str(known);
        left.push(STATEMENT_NAME_END);
    }
    left
}

#[async_trait]
impl QueryHook for Cursors {
    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        _sql: &str,
        _params: Option<&[Option<String>]>,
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
            SessionStatement::Deallocate { name } => {
                let noted: Option<String> = client.metadata_mut().remove(STATEMENT_NAMES_METADATA);
                if let (Some(name), Some(names)) = (name, &noted) {
                    let left: String = unnoted_statement(names, name);
                    client
                        .metadata_mut()
                        .insert(STATEMENT_NAMES_METADATA.to_owned(), left);
                }
                Some(portals(&*client).and_then(|store| deallocated(store, name.as_deref(), noted)))
            }
            SessionStatement::Discard { target } if target == DISCARD_ALL_TARGET => {
                if setting_frames::in_block(client.metadata()) {
                    return Some(Err(error(
                        ACTIVE_SQL_TRANSACTION,
                        DISCARD_ALL_IN_BLOCK.to_owned(),
                    )));
                }
                if client.metadata().contains_key(PIPELINING_METADATA) {
                    return Some(Err(error(
                        ACTIVE_SQL_TRANSACTION,
                        DISCARD_ALL_IN_PIPELINE.to_owned(),
                    )));
                }
                let noted: Option<String> = client.metadata_mut().remove(STATEMENT_NAMES_METADATA);
                let closed: PgWireResult<Response> = portals(&*client).and_then(|store| {
                    close(store, None)?;
                    deallocated(store, None, noted)
                });
                let before: Vec<(String, String)> = reported_settings(client.metadata());
                *client.metadata_mut() = reset_all(std::mem::take(client.metadata_mut()));
                Some(match (closed, report_changes(&before, client).await) {
                    (Ok(_), Ok(())) => Ok(Response::Execution(Tag::new(DISCARD_ALL_TAG))),
                    (Err(failure), _) | (_, Err(failure)) => Err(failure),
                })
            }
            SessionStatement::Discard { target } => Some(Ok(Response::Execution(Tag::new(
                &format!("DISCARD {target}"),
            )))),
            _ => None,
        }
    }
}
