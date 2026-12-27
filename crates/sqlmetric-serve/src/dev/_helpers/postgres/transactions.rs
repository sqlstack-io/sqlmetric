//! `Transactions`: answers `BEGIN`, `COMMIT`, `ROLLBACK` and savepoints as PostgreSQL does, keeping no transaction, since dev only reads, but restoring the settings a rolled-back block or savepoint changed (`setting_frames`), and refuses every other statement in a failed transaction, before any other hook answers it. Adapted from datafusion-postgres 0.19's transaction hook. The connection's transaction clock, which `now()` and `statement_timestamp()` read, is kept here too.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use pgwire::api::results::{Response, Tag};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::response::TransactionStatus;
use sqlmetric_engine::SessionStatement;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::_helpers::postgres::setting_frames::{self, SavepointRefusal};
use crate::dev::_helpers::postgres::settings::{report_changes, reported_settings};
use crate::dev::constants::{
    FAILED_TRANSACTION, FAILED_TRANSACTION_ABORTED, FEATURE_NOT_SUPPORTED, IN_FAILED_TRANSACTION,
    INVALID_SAVEPOINT, NO_ACTIVE_TRANSACTION, POSTGRES_EPOCH_MICROS, STATEMENT_START_METADATA,
    TRANSACTION_BLOCK_METADATA, TRANSACTION_START_METADATA,
};

/// The time now, in microseconds from 2000-01-01 UTC.
fn clock_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| {
            i64::try_from(since.as_micros()).unwrap_or(i64::MAX)
        })
        - POSTGRES_EPOCH_MICROS
}

/// `metadata`, a connection's, with the clock of a client message started, a simple query or an extended `Execute`: the message's arrival, which `statement_timestamp()` answers, and, outside a transaction block, the start of the implicit transaction its statements run in, which `now()` answers for each of them.
pub(crate) fn started_message(mut metadata: HashMap<String, String>) -> HashMap<String, String> {
    let now: String = clock_now().to_string();
    if !metadata.contains_key(TRANSACTION_BLOCK_METADATA) {
        metadata.insert(TRANSACTION_START_METADATA.to_owned(), now.clone());
    }
    metadata.insert(STATEMENT_START_METADATA.to_owned(), now);
    metadata
}

/// `metadata`, a connection's, with its transaction clock moved for `statement`, before it runs: `BEGIN` opens a block that keeps the transaction's start until `COMMIT` or `ROLLBACK` ends it, and the statement after either starts a new transaction now.
pub(crate) fn followed_transaction(
    statement: Option<&SessionStatement>,
    mut metadata: HashMap<String, String>,
) -> HashMap<String, String> {
    match statement {
        Some(SessionStatement::Begin) => {
            metadata.insert(TRANSACTION_BLOCK_METADATA.to_owned(), String::new());
        }
        Some(SessionStatement::Commit | SessionStatement::Rollback) => {
            metadata.remove(TRANSACTION_BLOCK_METADATA);
            metadata.insert(
                TRANSACTION_START_METADATA.to_owned(),
                clock_now().to_string(),
            );
        }
        _ => {}
    }
    metadata
}

/// The start of the transaction a statement runs in and the arrival of its message, in microseconds from 2000-01-01 UTC, from the connection's `metadata`; the time now for one not started, or not written as dev writes it.
pub(crate) fn transaction_clock(metadata: &HashMap<String, String>) -> (i64, i64) {
    let now: i64 = clock_now();
    let read = |key: &str| match metadata
        .get(key)
        .map(|micros: &String| micros.parse::<i64>())
    {
        Some(Ok(micros)) => micros,
        Some(Err(_)) | None => now,
    };
    (
        read(TRANSACTION_START_METADATA),
        read(STATEMENT_START_METADATA),
    )
}

/// Answers the transaction statements.
#[derive(Debug)]
pub(crate) struct Transactions;

/// PostgreSQL's error for a statement sent in a failed transaction.
fn aborted() -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        IN_FAILED_TRANSACTION.to_owned(),
        FAILED_TRANSACTION_ABORTED.to_owned(),
    )))
}

/// The answer to `statement` from a client whose transaction is `status`: a transaction statement's tag, or the error for any other statement in a failed transaction, a `SET`, `SHOW` or `SAVEPOINT` included, as PostgreSQL 17 refuses it; `ROLLBACK TO SAVEPOINT` is left to `savepoint_answer`.
fn answer(
    statement: Option<&SessionStatement>,
    status: TransactionStatus,
) -> Option<PgWireResult<Response>> {
    match (statement, status) {
        (Some(SessionStatement::Begin), TransactionStatus::Idle) => {
            Some(Ok(Response::TransactionStart(Tag::new("BEGIN"))))
        }
        (Some(SessionStatement::Begin), TransactionStatus::Transaction) => {
            Some(Ok(Response::Execution(Tag::new("BEGIN"))))
        }
        (Some(SessionStatement::RollbackTo { .. }), _) => None,
        (Some(SessionStatement::Commit), TransactionStatus::Error)
        | (Some(SessionStatement::Rollback), _) => {
            Some(Ok(Response::TransactionEnd(Tag::new("ROLLBACK"))))
        }
        (Some(SessionStatement::Commit), _) => {
            Some(Ok(Response::TransactionEnd(Tag::new("COMMIT"))))
        }
        (_, TransactionStatus::Error) => Some(Err(aborted())),
        _ => None,
    }
}

/// PostgreSQL's error for a savepoint statement, named `statement` in its message, that `refusal` keeps from changing anything.
fn savepoint_refused(refusal: &SavepointRefusal, statement: &str, name: &str) -> PgWireError {
    let (code, message): (&str, String) = match refusal {
        SavepointRefusal::OutsideBlock => (
            NO_ACTIVE_TRANSACTION,
            format!("{statement} can only be used in transaction blocks"),
        ),
        SavepointRefusal::Missing => (
            INVALID_SAVEPOINT,
            format!("savepoint \"{name}\" does not exist"),
        ),
    };
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        code.to_owned(),
        message,
    )))
}

/// What a savepoint statement did to a connection's metadata: the metadata it left, and either the statement's tag or why it changed nothing, with the statement named as PostgreSQL names it.
type SavepointDone = (
    HashMap<String, String>,
    Result<&'static str, (SavepointRefusal, &'static str)>,
);

/// `metadata` after the savepoint statement `statement`, with its tag, or unchanged with why it was refused (`setting_frames`); none for another statement.
fn savepoint_done(
    statement: &SessionStatement,
    metadata: HashMap<String, String>,
) -> Option<SavepointDone> {
    let (done, tag, named) = match statement {
        SessionStatement::RollbackTo { name } => (
            setting_frames::rolled_back_to(metadata.clone(), name),
            "ROLLBACK",
            "ROLLBACK TO SAVEPOINT",
        ),
        SessionStatement::Savepoint { name } => (
            setting_frames::saved(metadata.clone(), name),
            "SAVEPOINT",
            "SAVEPOINT",
        ),
        SessionStatement::Release { name } => (
            setting_frames::released(metadata.clone(), name),
            "RELEASE",
            "RELEASE SAVEPOINT",
        ),
        SessionStatement::SetTransaction => (Ok(metadata.clone()), "SET", "SET"),
        _ => return None,
    };
    Some(match done {
        Ok(changed) => (changed, Ok(tag)),
        Err(refusal) => (metadata, Err((refusal, named))),
    })
}

/// The answer to `statement`, a session statement SQLBabel read, sent on a connection with `metadata` in a transaction that has not failed or, for `ROLLBACK TO SAVEPOINT`, has, with the metadata it leaves: a savepoint set, released or returned to, its settings with it (`savepoint_done`), or PostgreSQL's error outside a block or for a savepoint never set; `ROLLBACK TO SAVEPOINT` refused in a failed transaction, which pgwire keeps failed; and the transaction settings answered without effect, since a session that only reads keeps none of them.
fn savepoint_answer(
    statement: &SessionStatement,
    status: TransactionStatus,
    metadata: HashMap<String, String>,
) -> (HashMap<String, String>, Option<PgWireResult<Response>>) {
    let name: &str = match statement {
        SessionStatement::RollbackTo { .. } if status == TransactionStatus::Error => {
            let refused: PgWireError = PgWireError::UserError(Box::new(ErrorInfo::new(
                "ERROR".to_owned(),
                FEATURE_NOT_SUPPORTED.to_owned(),
                FAILED_TRANSACTION.to_owned(),
            )));
            return (metadata, Some(Err(refused)));
        }
        SessionStatement::RollbackTo { name }
        | SessionStatement::Savepoint { name }
        | SessionStatement::Release { name } => name,
        _ => "",
    };
    match savepoint_done(statement, metadata.clone()) {
        Some((changed, Ok(tag))) => (changed, Some(Ok(Response::Execution(Tag::new(tag))))),
        Some((unchanged, Err((refusal, named)))) => (
            unchanged,
            Some(Err(savepoint_refused(&refusal, named, name))),
        ),
        None => (metadata, None),
    }
}

/// `metadata` with its transaction block's settings followed for `statement`, answered with `status` as `answer` answers it: a `BEGIN` keeps the block's start, a `COMMIT` keeps what it set but `SET LOCAL`, and a `ROLLBACK`, or a `COMMIT` of a failed transaction, restores the block's start (`setting_frames`).
fn followed_settings(
    statement: &SessionStatement,
    status: TransactionStatus,
    metadata: HashMap<String, String>,
) -> HashMap<String, String> {
    match statement {
        SessionStatement::Begin => setting_frames::begun(metadata),
        SessionStatement::Commit => {
            setting_frames::ended(metadata, status != TransactionStatus::Error)
        }
        SessionStatement::Rollback => setting_frames::ended(metadata, false),
        _ => metadata,
    }
}

#[async_trait]
impl QueryHook for Transactions {
    async fn handle_query(
        &self,
        _sql: &str,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        (client.transaction_status() == TransactionStatus::Error).then(|| Err(aborted()))
    }

    async fn handle_execute(
        &self,
        _sql: &str,
        _params: &[Option<String>],
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        (client.transaction_status() == TransactionStatus::Error).then(|| Err(aborted()))
    }

    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        _sql: &str,
        _params: Option<&[Option<String>]>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let status: TransactionStatus = client.transaction_status();
        let before: Vec<(String, String)> = reported_settings(client.metadata());
        let metadata: HashMap<String, String> = std::mem::take(client.metadata_mut());
        let (metadata, answered) = match answer(Some(statement), status) {
            Some(Ok(response)) => (
                followed_settings(statement, status, metadata),
                Some(Ok(response)),
            ),
            Some(Err(error)) => (metadata, Some(Err(error))),
            None => savepoint_answer(statement, status, metadata),
        };
        *client.metadata_mut() = metadata;
        let answered: PgWireResult<Response> = answered?;
        if let Err(error) = report_changes(&before, client).await {
            return Some(Err(error));
        }
        Some(answered)
    }
}
