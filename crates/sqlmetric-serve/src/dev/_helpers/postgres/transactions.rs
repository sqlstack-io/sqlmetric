//! `Transactions`: answers `BEGIN`, `COMMIT` and `ROLLBACK` as PostgreSQL does, without keeping a transaction, since dev only reads, and refuses every other statement in a failed transaction, before any other hook answers it. Adapted from datafusion-postgres 0.19's transaction hook.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::common::{DFSchema, ParamValues};
use datafusion::logical_expr::{EmptyRelation, LogicalPlan};
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use pgwire::api::ClientInfo;
use pgwire::api::results::{Response, Tag};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::response::TransactionStatus;

use crate::dev::_helpers::postgres::hooks::{HookClient, QueryHook};
use crate::dev::constants::{FAILED_TRANSACTION_ABORTED, IN_FAILED_TRANSACTION};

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

/// The answer to `statement` from a client whose transaction is `status`: a transaction statement's tag, or the error for any other statement in a failed transaction, a `SET`, `SHOW` or `SAVEPOINT` included, as PostgreSQL 17 refuses it; `ROLLBACK TO SAVEPOINT` is left to the statement guard.
fn answer(statement: &Statement, status: TransactionStatus) -> Option<PgWireResult<Response>> {
    match (statement, status) {
        (Statement::StartTransaction { .. }, TransactionStatus::Idle) => {
            Some(Ok(Response::TransactionStart(Tag::new("BEGIN"))))
        }
        (Statement::StartTransaction { .. }, TransactionStatus::Transaction) => {
            Some(Ok(Response::Execution(Tag::new("BEGIN"))))
        }
        (
            Statement::Rollback {
                savepoint: Some(_), ..
            },
            _,
        ) => None,
        (Statement::Commit { .. }, TransactionStatus::Error) | (Statement::Rollback { .. }, _) => {
            Some(Ok(Response::TransactionEnd(Tag::new("ROLLBACK"))))
        }
        (Statement::Commit { .. }, _) => Some(Ok(Response::TransactionEnd(Tag::new("COMMIT")))),
        (_, TransactionStatus::Error) => Some(Err(aborted())),
        _ => None,
    }
}

#[async_trait]
impl QueryHook for Transactions {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        _session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        answer(statement, client.transaction_status())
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
        answer(statement, client.transaction_status())
    }
}
