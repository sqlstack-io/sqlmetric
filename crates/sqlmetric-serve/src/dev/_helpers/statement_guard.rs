//! The statements a client may send: queries, the session settings clients send on connecting, transactions and cursors.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::common::{DFSchema, ParamValues};
use datafusion::execution::context::SQLOptions;
use datafusion::logical_expr::{EmptyRelation, LogicalPlan};
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as DataFusionStatement;
use datafusion::sql::sqlparser::ast::{Query, Set, Statement};
use datafusion_postgres::QueryHook;
use datafusion_postgres::hooks::HookClient;
use datafusion_postgres::pgwire::api::ClientInfo;
use datafusion_postgres::pgwire::api::results::{Response, Tag};
use datafusion_postgres::pgwire::error::{ErrorInfo, PgWireError, PgWireResult};

/// The session variables datafusion-postgres keeps per connection; any other `SET` is answered without effect, so no client changes the shared DataFusion settings.
const CONNECTION_VARIABLES: [&str; 7] = [
    "statement_timeout",
    "datestyle",
    "bytea_output",
    "intervalstyle",
    "application_name",
    "extra_float_digits",
    "search_path",
];

/// Refuses every statement but a query, a connection setting, a transaction or a cursor statement, before DataFusion plans it.
#[derive(Debug)]
pub(crate) struct StatementGuard;

/// What the guard does with a statement.
enum Verdict {
    /// Hand it on to the next hook and then DataFusion.
    Pass,
    /// Answer `SET` without changing anything.
    IgnoreSet,
    /// Refuse it.
    Refuse,
}

/// The guard's verdict on `statement`, a query refused when its plan would create, change or drop anything, such as `SELECT ... INTO`.
async fn verdict(statement: &Statement, session_context: &SessionContext) -> Verdict {
    match kind(statement) {
        Verdict::Pass if !read_only(statement, session_context).await => Verdict::Refuse,
        verdict => verdict,
    }
}

/// Whether every query `statement` runs, its own or a cursor's, plans to reads only; a query that does not plan passes, for DataFusion to report.
async fn read_only(statement: &Statement, session_context: &SessionContext) -> bool {
    let queries: Vec<Box<Query>> = match statement {
        Statement::Query(query) => vec![query.clone()],
        Statement::Declare { stmts } => stmts
            .iter()
            .filter_map(|declare| declare.for_query.clone())
            .collect(),
        _ => Vec::new(),
    };
    let reads_only: SQLOptions = SQLOptions::new()
        .with_allow_ddl(false)
        .with_allow_dml(false)
        .with_allow_statements(false);
    for query in queries {
        let planned = session_context
            .state()
            .statement_to_plan(DataFusionStatement::Statement(Box::new(Statement::Query(
                query,
            ))))
            .await;
        if let Ok(plan) = planned
            && reads_only.verify_plan(&plan).is_err()
        {
            return false;
        }
    }
    true
}

/// What the guard does with `statement` by its kind alone.
fn kind(statement: &Statement) -> Verdict {
    match statement {
        Statement::Query(_)
        | Statement::StartTransaction { .. }
        | Statement::Commit { .. }
        | Statement::Rollback { .. }
        | Statement::Declare { .. }
        | Statement::Fetch { .. }
        | Statement::Close { .. }
        | Statement::ShowVariable { .. }
        | Statement::ShowVariables { .. } => Verdict::Pass,
        Statement::Set(Set::SetTimeZone { local: false, .. }) => Verdict::Pass,
        Statement::Set(Set::SingleAssignment {
            scope: None,
            hivevar: false,
            variable,
            ..
        }) if CONNECTION_VARIABLES.contains(&variable.to_string().to_lowercase().as_str()) => {
            Verdict::Pass
        }
        Statement::Set(_) => Verdict::IgnoreSet,
        _ => Verdict::Refuse,
    }
}

/// The error a refused statement gets: SQLSTATE 0A000, feature not supported.
fn refused() -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        "0A000".to_owned(),
        "sqlmetric dev answers only queries over semantic views; this statement is refused"
            .to_owned(),
    )))
}

#[async_trait]
impl QueryHook for StatementGuard {
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        match verdict(statement, session_context).await {
            Verdict::Pass => None,
            Verdict::IgnoreSet => Some(Ok(Response::Execution(Tag::new("SET")))),
            Verdict::Refuse => Some(Err(refused())),
        }
    }

    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        _client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>> {
        match verdict(statement, session_context).await {
            Verdict::Pass => None,
            Verdict::IgnoreSet => Some(Ok(LogicalPlan::EmptyRelation(EmptyRelation {
                produce_one_row: false,
                schema: Arc::new(DFSchema::empty()),
            }))),
            Verdict::Refuse => Some(Err(refused())),
        }
    }

    async fn handle_extended_query(
        &self,
        statement: &Statement,
        _logical_plan: &LogicalPlan,
        _params: &ParamValues,
        session_context: &SessionContext,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        match verdict(statement, session_context).await {
            Verdict::Pass => None,
            Verdict::IgnoreSet => Some(Ok(Response::Execution(Tag::new("SET")))),
            Verdict::Refuse => Some(Err(refused())),
        }
    }
}
