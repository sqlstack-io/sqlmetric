//! `Transactions`: answers `BEGIN`, `COMMIT` and `ROLLBACK` as PostgreSQL does, without keeping a transaction, since dev only reads, and refuses every other statement in a failed transaction, before any other hook answers it. Adapted from datafusion-postgres 0.19's transaction hook. The connection's transaction clock, which `now()` and `statement_timestamp()` read, is kept here too.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use datafusion::common::{DFSchema, ParamValues};
use datafusion::logical_expr::{EmptyRelation, LogicalPlan};
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use pgwire::api::ClientInfo;
use pgwire::api::results::{Response, Tag};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::response::TransactionStatus;
use sqlmetric_engine::SessionStatement;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::constants::{
    FAILED_TRANSACTION, FAILED_TRANSACTION_ABORTED, FEATURE_NOT_SUPPORTED, IN_FAILED_TRANSACTION,
    POSTGRES_EPOCH_MICROS, STATEMENT_START_METADATA, TRANSACTION_BLOCK_METADATA,
    TRANSACTION_START_METADATA,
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

/// The transaction statement `statement`, one only the fallback's parser read, is, in the form SQLBabel's reading gives it.
pub(crate) fn fallback_transaction(statement: &Statement) -> Option<SessionStatement> {
    match statement {
        Statement::StartTransaction { .. } => Some(SessionStatement::Begin),
        Statement::Commit { .. } => Some(SessionStatement::Commit),
        Statement::Rollback {
            savepoint: None, ..
        } => Some(SessionStatement::Rollback),
        Statement::Rollback {
            savepoint: Some(_), ..
        } => Some(SessionStatement::RollbackTo),
        _ => None,
    }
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

/// The answer to `statement` from a client whose transaction is `status`: a transaction statement's tag, or the error for any other statement in a failed transaction, a `SET`, `SHOW` or `SAVEPOINT` included, as PostgreSQL 17 refuses it; `ROLLBACK TO SAVEPOINT` is left to `savepoint_answer`, or, on the fallback, the statement guard.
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
        (Some(SessionStatement::RollbackTo), _) => None,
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

/// The answer to `statement`, a session statement SQLBabel read, in a transaction that has not failed or, for `ROLLBACK TO SAVEPOINT`, has: a savepoint statement is answered without effect, since dev keeps none, and `ROLLBACK TO SAVEPOINT` refused in a failed transaction, which no savepoint can return from; `SET LOCAL` and the transaction settings are answered without effect, since a session that only reads keeps none of them.
fn savepoint_answer(
    statement: &SessionStatement,
    status: TransactionStatus,
) -> Option<PgWireResult<Response>> {
    let tag: &str = match statement {
        SessionStatement::RollbackTo if status == TransactionStatus::Error => {
            return Some(Err(PgWireError::UserError(Box::new(ErrorInfo::new(
                "ERROR".to_owned(),
                FEATURE_NOT_SUPPORTED.to_owned(),
                FAILED_TRANSACTION.to_owned(),
            )))));
        }
        SessionStatement::RollbackTo => "ROLLBACK",
        SessionStatement::Savepoint => "SAVEPOINT",
        SessionStatement::Release => "RELEASE",
        SessionStatement::SetTransaction => "SET",
        _ => return None,
    };
    Some(Ok(Response::Execution(Tag::new(tag))))
}

#[async_trait]
impl QueryHook for Transactions {
    async fn handle_engine_query(
        &self,
        _sql: &str,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        (client.transaction_status() == TransactionStatus::Error).then(|| Err(aborted()))
    }

    async fn handle_engine_execute(
        &self,
        _sql: &str,
        _params: &ParamValues,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        (client.transaction_status() == TransactionStatus::Error).then(|| Err(aborted()))
    }

    async fn handle_session_statement(
        &self,
        statement: &SessionStatement,
        _sql: &str,
        _params: Option<&ParamValues>,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        let status: TransactionStatus = client.transaction_status();
        answer(Some(statement), status).or_else(|| savepoint_answer(statement, status))
    }

    async fn handle_simple_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        answer(
            fallback_transaction(statement).as_ref(),
            client.transaction_status(),
        )
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        _client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        matches!(
            statement,
            Statement::StartTransaction { .. }
                | Statement::Commit { .. }
                | Statement::Rollback { .. }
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
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        answer(
            fallback_transaction(statement).as_ref(),
            client.transaction_status(),
        )
    }
}
