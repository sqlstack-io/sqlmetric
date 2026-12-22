//! `TimedQueries`, `TimedStatements` and `DevHandlers`: datafusion-postgres's query handling, with each statement's `statement_timeout` bounding the whole statement, its rows included, as PostgreSQL bounds it, where datafusion-postgres bounds only the plan's creation and streams the rows unbounded; their text values are written as PostgreSQL writes them (`wire_text`).

use std::collections::HashMap;
use std::fmt::Debug;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use datafusion::logical_expr::LogicalPlan;
use datafusion::sql::sqlparser::ast::Statement;
use datafusion_postgres::pgwire::api::DEFAULT_NAME;
use datafusion_postgres::pgwire::api::auth::StartupHandler;
use datafusion_postgres::pgwire::api::auth::noop::NoopStartupHandler;
use datafusion_postgres::pgwire::api::cancel::{CancelHandler, DefaultCancelHandler};
use datafusion_postgres::pgwire::api::portal::{Format, Portal};
use datafusion_postgres::pgwire::api::query::{ExtendedQueryHandler, SimpleQueryHandler};
use datafusion_postgres::pgwire::api::results::{FieldInfo, Response, SendableRowStream};
use datafusion_postgres::pgwire::api::stmt::QueryParser;
use datafusion_postgres::pgwire::api::store::PortalStore;
use datafusion_postgres::pgwire::api::{
    ClientInfo, ClientPortalStore, ConnectionManager, PgWireServerHandlers, Type,
};
use datafusion_postgres::pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use datafusion_postgres::pgwire::messages::extendedquery::Execute;
use datafusion_postgres::pgwire::messages::startup::ParameterStatus;
use datafusion_postgres::pgwire::messages::{PgWireBackendMessage, PgWireFrontendMessage};
use datafusion_postgres::{DfSessionService, Parser};
use futures::{Sink, SinkExt, StreamExt};
use tokio::time::{Instant, timeout, timeout_at};

use crate::dev::_helpers::postgres::kept_subqueries::SubqueryKeeper;
use crate::dev::_helpers::postgres::wire_text::{float_digits, postgres_text};
use crate::dev::constants::{
    QUERY_CANCELED, SERVER_VERSION, SERVER_VERSION_SETTING, STATEMENT_TIMED_OUT,
    STATEMENT_TIMEOUT_METADATA,
};

/// The handlers dev serves with: queries answered through `session`, prepared statements through `statements`, which wraps it, clients signed in without authentication, as datafusion-postgres signs them in, and their statements cancelled through `connections`.
pub(crate) struct DevHandlers {
    pub(crate) session: Arc<DfSessionService>,
    pub(crate) keeper: Arc<SubqueryKeeper>,
    pub(crate) statements: Arc<TimedStatements>,
    pub(crate) connections: Arc<ConnectionManager>,
}

impl PgWireServerHandlers for DevHandlers {
    fn simple_query_handler(&self) -> Arc<impl SimpleQueryHandler> {
        Arc::new(TimedQueries {
            session: Arc::clone(&self.session),
            keeper: Arc::clone(&self.keeper),
        })
    }

    fn extended_query_handler(&self) -> Arc<impl ExtendedQueryHandler> {
        Arc::clone(&self.statements)
    }

    fn startup_handler(&self) -> Arc<impl StartupHandler> {
        Arc::new(DevStartup {
            connections: Arc::clone(&self.connections),
        })
    }

    fn cancel_handler(&self) -> Arc<impl CancelHandler> {
        Arc::new(DefaultCancelHandler::new(Arc::clone(&self.connections)))
    }
}

/// Signs a client in without authentication, registers its connection in `connections`, so its statements can be cancelled, and reports `SERVER_VERSION`, the PostgreSQL whose catalog dev answers, after pgwire's own report, since clients keep the last one they are sent and choose their catalog queries by it.
pub(crate) struct DevStartup {
    pub(crate) connections: Arc<ConnectionManager>,
}

#[async_trait]
impl NoopStartupHandler for DevStartup {
    fn connection_manager(&self) -> Option<Arc<ConnectionManager>> {
        Some(Arc::clone(&self.connections))
    }

    async fn post_startup<C>(
        &self,
        client: &mut C,
        _message: PgWireFrontendMessage,
    ) -> PgWireResult<()>
    where
        C: ClientInfo + Sink<PgWireBackendMessage> + Unpin + Send,
        C::Error: Debug,
        PgWireError: From<<C as Sink<PgWireBackendMessage>>::Error>,
    {
        client
            .send(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                SERVER_VERSION_SETTING.to_string(),
                SERVER_VERSION.to_string(),
            )))
            .await?;
        Ok(())
    }
}

/// `session`, datafusion-postgres's simple queries, their subqueries kept by `keeper`, each statement's rows failing with PostgreSQL's error once they outlast the client's `statement_timeout`, as read after the message's statements run, so a `SET` among them applies, and counted from the statement's first row, so each statement of a message has its own.
pub(crate) struct TimedQueries {
    pub(crate) session: Arc<DfSessionService>,
    pub(crate) keeper: Arc<SubqueryKeeper>,
}

/// `session`, datafusion-postgres's prepared statements, parsed by `parser`, each `Execute` of a portal bounded by the client's `statement_timeout` from the moment it arrives, as PostgreSQL bounds it, so a client reading a portal in batches may pause between them; `clocks` holds each open portal's clock, by its connection and name.
pub(crate) struct TimedStatements {
    pub(crate) session: Arc<DfSessionService>,
    pub(crate) parser: Arc<KeptSubqueriesParser>,
    pub(crate) clocks: Mutex<HashMap<(SocketAddr, String), Weak<Clock>>>,
}

/// `parser`, datafusion-postgres's parser of prepared statements, given each statement with the subqueries of its select lists kept by `keeper`.
pub(crate) struct KeptSubqueriesParser {
    pub(crate) parser: Arc<Parser>,
    pub(crate) keeper: Arc<SubqueryKeeper>,
}

/// When the rows of a statement must end: `deadline`, once set, or `limit` after its first row is asked for.
pub(crate) struct Clock {
    pub(crate) limit: Duration,
    pub(crate) deadline: Mutex<Option<Instant>>,
}

#[async_trait]
impl SimpleQueryHandler for TimedQueries {
    async fn do_query<C>(&self, client: &mut C, query: &str) -> PgWireResult<Vec<Response>>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore,
        C::Error: std::fmt::Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let query: &str = &self.keeper.kept(query).await;
        let responses: Vec<Response> = match limit(client) {
            Some(limit) => timeout(
                limit,
                SimpleQueryHandler::do_query(self.session.as_ref(), client, query),
            )
            .await
            .map_err(|_| timed_out())??,
            None => SimpleQueryHandler::do_query(self.session.as_ref(), client, query).await?,
        };
        let digits: i8 = float_digits(client);
        let responses = responses
            .into_iter()
            .map(|response: Response| postgres_text(response, digits));
        let Some(limit) = limit(client) else {
            return Ok(responses.collect());
        };
        Ok(responses
            .map(|response: Response| {
                bounded(
                    response,
                    Arc::new(Clock {
                        limit,
                        deadline: Mutex::new(None),
                    }),
                )
            })
            .collect())
    }
}

#[async_trait]
impl ExtendedQueryHandler for TimedStatements {
    type Statement = (String, Option<(Statement, LogicalPlan)>);
    type QueryParser = KeptSubqueriesParser;

    fn query_parser(&self) -> Arc<Self::QueryParser> {
        Arc::clone(&self.parser)
    }

    async fn on_execute<C>(&self, client: &mut C, message: Execute) -> PgWireResult<()>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore<Statement = Self::Statement>,
        C::Error: std::fmt::Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let key: (SocketAddr, String) = (
            client.socket_addr(),
            message
                .name
                .clone()
                .unwrap_or_else(|| DEFAULT_NAME.to_owned()),
        );
        let clock: Option<Arc<Clock>> = self
            .clocks
            .lock()
            .map_err(|_| locked())?
            .get(&key)
            .and_then(Weak::upgrade);
        if let Some(clock) = clock {
            *clock.deadline.lock().map_err(|_| locked())? = Some(Instant::now() + clock.limit);
        }
        self._on_execute(client, message).await
    }

    async fn do_query<C>(
        &self,
        client: &mut C,
        portal: &Portal<Self::Statement>,
        max_rows: usize,
    ) -> PgWireResult<Response>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore<Statement = Self::Statement>,
        C::Error: std::fmt::Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let digits: i8 = float_digits(client);
        let Some(limit) = limit(client) else {
            return Ok(postgres_text(
                ExtendedQueryHandler::do_query(self.session.as_ref(), client, portal, max_rows)
                    .await?,
                digits,
            ));
        };
        let clock: Arc<Clock> = Arc::new(Clock {
            limit,
            deadline: Mutex::new(Some(Instant::now() + limit)),
        });
        let response: Response = timeout(
            limit,
            ExtendedQueryHandler::do_query(self.session.as_ref(), client, portal, max_rows),
        )
        .await
        .map_err(|_| timed_out())??;
        let mut clocks = self.clocks.lock().map_err(|_| locked())?;
        clocks.retain(|_, clock: &mut Weak<Clock>| clock.strong_count() > 0);
        clocks.insert(
            (client.socket_addr(), portal.name.clone()),
            Arc::downgrade(&clock),
        );
        Ok(bounded(postgres_text(response, digits), clock))
    }
}

#[async_trait]
impl QueryParser for KeptSubqueriesParser {
    type Statement = <Parser as QueryParser>::Statement;

    async fn parse_sql<C>(
        &self,
        client: &C,
        sql: &str,
        types: &[Option<Type>],
    ) -> PgWireResult<Option<Self::Statement>>
    where
        C: ClientInfo + Unpin + Send + Sync,
    {
        self.parser
            .parse_sql(client, &self.keeper.kept(sql).await, types)
            .await
    }

    fn get_parameter_types(&self, statement: &Self::Statement) -> PgWireResult<Vec<Type>> {
        self.parser.get_parameter_types(statement)
    }

    fn get_result_schema(
        &self,
        statement: &Self::Statement,
        column_format: Option<&Format>,
    ) -> PgWireResult<Vec<FieldInfo>> {
        self.parser.get_result_schema(statement, column_format)
    }
}

/// The client's `statement_timeout`; none when it has none, or 0, which turns it off, or datafusion-postgres kept no number of milliseconds.
fn limit(client: &(impl ClientInfo + ?Sized)) -> Option<Duration> {
    match client
        .metadata()
        .get(STATEMENT_TIMEOUT_METADATA)?
        .parse::<u64>()
    {
        Ok(0) | Err(_) => None,
        Ok(milliseconds) => Some(Duration::from_millis(milliseconds)),
    }
}

/// `response` with its rows, when it has rows, ending at `clock`'s deadline with PostgreSQL's timeout error; the rows not yet read are dropped, which stops the work computing them. The deadline is checked before each row as well as while waiting for one, since a stream whose rows are always ready would never let a timer fire.
fn bounded(response: Response, clock: Arc<Clock>) -> Response {
    let Response::Query(mut query) = response else {
        return response;
    };
    let rows: SendableRowStream =
        std::mem::replace(&mut query.data_rows, Box::pin(futures::stream::empty()));
    query.data_rows = Box::pin(futures::stream::unfold(
        Some((rows, clock)),
        |state: Option<(SendableRowStream, Arc<Clock>)>| async move {
            let (mut rows, clock) = state?;
            let deadline: Instant = match clock.deadline.lock() {
                Ok(mut deadline) => *deadline.get_or_insert_with(|| Instant::now() + clock.limit),
                Err(_) => return Some((Err(locked()), None)),
            };
            if Instant::now() >= deadline {
                return Some((Err(timed_out()), None));
            }
            match timeout_at(deadline, rows.next()).await {
                Ok(Some(row)) => Some((row, Some((rows, clock)))),
                Ok(None) => None,
                Err(_) => Some((Err(timed_out()), None)),
            }
        },
    ));
    Response::Query(query)
}

/// PostgreSQL's error for a statement that outlasted its `statement_timeout`.
fn timed_out() -> PgWireError {
    PgWireError::UserError(Box::new(ErrorInfo::new(
        "ERROR".to_owned(),
        QUERY_CANCELED.to_owned(),
        STATEMENT_TIMED_OUT.to_owned(),
    )))
}

/// The error for a clock another statement's failure left unreadable.
fn locked() -> PgWireError {
    PgWireError::ApiError("a statement's clock was left unreadable by a failed statement".into())
}
