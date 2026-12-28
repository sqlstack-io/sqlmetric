//! `DevHandlers`: how dev answers a Postgres client. `TimedQueries` and `TimedStatements` pass each statement through the hooks, then answer it with the engine, which refuses with 0A000 what it does not answer yet, with each statement's `statement_timeout` bounding the whole statement, its rows included, as PostgreSQL bounds it; their text values are written as PostgreSQL writes them (`wire_text`). Adapted from datafusion-postgres 0.19's handlers.

use std::collections::HashMap;
use std::fmt::Debug;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use futures::{Sink, SinkExt, StreamExt, TryStreamExt};
use pgwire::api::DEFAULT_NAME;
use pgwire::api::auth::StartupHandler;
use pgwire::api::auth::noop::NoopStartupHandler;
use pgwire::api::cancel::{CancelHandler, DefaultCancelHandler};
use pgwire::api::portal::{Format, Portal};
use pgwire::api::query::{ExtendedQueryHandler, SimpleQueryHandler};
use pgwire::api::results::{FieldInfo, Response, SendableRowStream};
use pgwire::api::stmt::QueryParser;
use pgwire::api::stmt::StoredStatement;
use pgwire::api::store::PortalStore;
use pgwire::api::{ClientInfo, ClientPortalStore, ConnectionManager, PgWireServerHandlers, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::data::DataRow;
use pgwire::messages::extendedquery::{
    Close, CloseComplete, Execute, Parse, ParseComplete, Sync as PgSync, TARGET_TYPE_BYTE_PORTAL,
    TARGET_TYPE_BYTE_STATEMENT,
};
use pgwire::messages::response::ReadyForQuery;
use pgwire::messages::response::TransactionStatus;
use pgwire::messages::simplequery::Query;
use pgwire::messages::startup::ParameterStatus;
use pgwire::messages::{PgWireBackendMessage, PgWireFrontendMessage};
use sqlmetric_engine::{
    EngineError, Session, SessionStatement, Statement, Value, parse_statements, session_statement,
    writes_float_text,
};
use tokio::time::{Instant, timeout, timeout_at};

use crate::dev::_helpers::postgres::cursors::{
    declare_engine_cursor, noted_statement, unnoted_statement,
};
use crate::dev::_helpers::postgres::engine::{
    engine_cursor_rows, engine_fields, engine_parameter_types, engine_parameters,
    engine_parse_session, engine_prepared, engine_relations, engine_response, engine_session,
    engine_simple_response, parameter_texts, refused, unanswered,
};
use crate::dev::_helpers::postgres::hooks::{HookClient, Prepared, QueryHook};
use crate::dev::_helpers::postgres::setting_frames;
use crate::dev::_helpers::postgres::settings::{
    apply_startup_options, reported_settings, shown_column, shown_fields, shown_zone,
};
use crate::dev::_helpers::postgres::sign_in::{SignIn, SignInStartup};
use crate::dev::_helpers::postgres::transactions::{followed_transaction, started_message};
use crate::dev::_helpers::postgres::wire_text::{float_digits, postgres_text};
use crate::dev::constants::{
    DATESTYLE_PARAMETER, DEFAULT_FLOAT_DIGITS, FEATURE_NOT_SUPPORTED, FLOAT_TEXT_CURSOR,
    PARAMETER_SETTINGS, PIPELINING_METADATA, QUERY_CANCELED, SEARCH_PATH_SETTING, SERVER_VERSION,
    SERVER_VERSION_SETTING, STARTUP_SETTING_PREFIX, STATEMENT_NAMES_METADATA, STATEMENT_TIMED_OUT,
    STATEMENT_TIMEOUT_METADATA, TIME_ZONE_COLUMN, TIME_ZONE_METADATA,
};
use crate::dev::models::{CatalogRelations, ViewCatalog};

/// The handlers dev and serve answer with: queries answered by `queries`, prepared statements by `statements`, clients signed in by token through `sign_in` when given, else without authentication, and their statements cancelled through `connections`.
pub(crate) struct DevHandlers {
    pub(crate) queries: Arc<TimedQueries>,
    pub(crate) statements: Arc<TimedStatements>,
    pub(crate) connections: Arc<ConnectionManager>,
    pub(crate) sign_in: Option<Arc<SignIn>>,
}

impl PgWireServerHandlers for DevHandlers {
    fn simple_query_handler(&self) -> Arc<impl SimpleQueryHandler> {
        Arc::clone(&self.queries)
    }

    fn extended_query_handler(&self) -> Arc<impl ExtendedQueryHandler> {
        Arc::clone(&self.statements)
    }

    fn startup_handler(&self) -> Arc<impl StartupHandler> {
        Arc::new(SignInStartup {
            dev: DevStartup {
                connections: Arc::clone(&self.connections),
            },
            sign_in: self.sign_in.clone(),
        })
    }

    fn cancel_handler(&self) -> Arc<impl CancelHandler> {
        Arc::new(DefaultCancelHandler::new(Arc::clone(&self.connections)))
    }
}

/// Signs a client in without authentication, registers its connection in `connections`, so its statements can be cancelled, keeps a `TimeZone` it gave in any case under one key, by the name PostgreSQL shows (`shown_zone`), keeps apart each setting of `PARAMETER_SETTINGS` the client gave, for `RESET` to restore, applies the settings of its `options` parameter (`apply_startup_options`), refusing one PostgreSQL refuses with a FATAL error, and reports `SERVER_VERSION`, the PostgreSQL whose catalog dev answers, each setting those options changed, the `DateStyle`, which pgwire reports as `ISO, YMD`, the `TimeZone`, which pgwire reports as Etc/UTC, and the `search_path` `SHOW` answers, after pgwire's own reports, since clients keep the last one they are sent and choose their catalog queries by it.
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
        let zone: Option<(String, String)> = client
            .metadata()
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(TIME_ZONE_METADATA))
            .map(|(name, value)| (name.clone(), shown_zone(value)));
        if let Some((name, value)) = zone {
            client.metadata_mut().remove(&name);
            client
                .metadata_mut()
                .insert(TIME_ZONE_METADATA.to_owned(), value);
        }
        let mut startup: Vec<(String, String)> = Vec::new();
        for (name, value) in client.metadata() {
            let setting: String = name.to_lowercase();
            if setting == TIME_ZONE_METADATA
                || PARAMETER_SETTINGS.iter().any(|(kept, _)| *kept == setting)
            {
                startup.push((format!("{STARTUP_SETTING_PREFIX}{setting}"), value.clone()));
            }
        }
        client.metadata_mut().extend(startup);
        let given: Vec<(String, String)> = reported_settings(client.metadata());
        *client.metadata_mut() = apply_startup_options(std::mem::take(client.metadata_mut()))?;
        let reported: Vec<(String, String)> = reported_settings(client.metadata());
        let mut reports: Vec<(String, String)> =
            vec![(SERVER_VERSION_SETTING.to_owned(), SERVER_VERSION.to_owned())];
        reports.extend(
            reported
                .iter()
                .filter(|setting: &&(String, String)| {
                    setting.0 != SEARCH_PATH_SETTING
                        && (!given.contains(setting)
                            || setting.0 == DATESTYLE_PARAMETER
                            || setting.0 == TIME_ZONE_COLUMN)
                })
                .cloned(),
        );
        let search_path: Option<(String, String)> = reported
            .into_iter()
            .find(|(name, _)| name == SEARCH_PATH_SETTING);
        reports.extend(search_path);
        for (name, value) in reports {
            client
                .send(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                    name, value,
                )))
                .await?;
        }
        Ok(())
    }
}

/// What every statement is answered from: `hooks`, which may answer it first, in order, then the engine, over the views of the client's own catalog, which signing in gives it, else of `catalog`.
pub(crate) struct DevService {
    pub(crate) hooks: Vec<Arc<dyn QueryHook>>,
    /// The semantic views the engine reads for a client signed in without a catalog of its own, and their listings.
    pub(crate) catalog: ViewCatalog,
}

impl DevService {
    /// The answer to `statement`, a session statement, `sql` as the client wrote it, sent as a simple query, or as a prepared statement's `Execute` bound to `params`, after its transaction clock is moved (`followed_transaction`): the first hook's, else, for a `DECLARE`, a cursor over the engine's rows, each float in its shortest form so a `FETCH` rounds it once for the setting then, within the client's `statement_timeout`. An error computing the cursor's rows is raised at its first `FETCH` (`engine_cursor_rows`), and a `FETCH` that fails, by timing out too, closes its cursor, whose rows it read are lost, as PostgreSQL's failed transaction drops its cursors; a `DECLARE` of a query the engine does not answer is refused once the hooks have seen it.
    async fn session_response(
        &self,
        statement: &SessionStatement,
        sql: &str,
        params: Option<&[Option<String>]>,
        client: &mut (dyn HookClient + Send + Sync),
    ) -> PgWireResult<Response> {
        let session: Session = engine_session(&*client);
        let declared: Option<PgWireResult<Response>> = match statement {
            SessionStatement::Declare { query, .. } => Some(
                match engine_prepared(query, &[], &session, &engine_relations(client, self)) {
                    Ok(Some(prepared)) if writes_float_text(&prepared) => {
                        Err(refused(EngineError {
                            code: FEATURE_NOT_SUPPORTED,
                            message: FLOAT_TEXT_CURSOR.to_owned(),
                        }))
                    }
                    Ok(Some(prepared)) => {
                        let shortest: Session = Session {
                            extra_float_digits: DEFAULT_FLOAT_DIGITS,
                            ..session
                        };
                        within(limit(&*client), engine_cursor_rows(&prepared, &shortest)).await
                    }
                    Ok(None) => Err(unanswered()),
                    Err(error) => Err(error),
                },
            ),
            _ => None,
        };
        *client.metadata_mut() =
            followed_transaction(Some(statement), std::mem::take(client.metadata_mut()));
        let answered: PgWireResult<Response> = within(limit(&*client), async {
            for hook in &self.hooks {
                if let Some(response) = hook
                    .handle_session_statement(statement, sql, params, client)
                    .await
                {
                    return response;
                }
            }
            match (statement, declared) {
                (SessionStatement::Declare { name, .. }, Some(rows)) => {
                    declare_engine_cursor(&*client, name, sql, rows?).await
                }
                _ => Err(unanswered()),
            }
        })
        .await;
        if let (SessionStatement::Fetch { name, .. }, Err(_), Some(store)) =
            (statement, &answered, client.portals())
        {
            store.rm_portal(name);
        }
        answered
    }

    /// The answer to `statement`, a query sent as a simple query: the first hook's, else the engine's rows, or its refusal when it does not answer it.
    async fn query_response(
        &self,
        statement: &Statement,
        client: &mut (dyn HookClient + Send + Sync),
    ) -> PgWireResult<Response> {
        let session: Session = engine_session(&*client);
        let prepared = engine_prepared(statement, &[], &session, &engine_relations(client, self));
        for hook in &self.hooks {
            if let Some(response) = hook.handle_query(statement.text(), client).await {
                return response;
            }
        }
        let prepared: Arc<sqlmetric_engine::Prepared> = prepared?.ok_or_else(unanswered)?;
        engine_simple_response(&prepared, &session).await
    }
}

/// Simple queries, each statement's rows failing with PostgreSQL's error once they outlast the client's `statement_timeout`, as it stands once the statement has run, so a `SET` before it in the message applies, and counted from the statement's first row, so each statement of a message has its own.
pub(crate) struct TimedQueries {
    pub(crate) service: Arc<DevService>,
}

/// Prepared statements, parsed by `parser`, each `Execute` of a portal bounded by the client's `statement_timeout` from the moment it arrives, as PostgreSQL bounds it, so a client reading a portal in batches may pause between them; `clocks` holds each open portal's clock, by its connection and name.
pub(crate) struct TimedStatements {
    pub(crate) service: Arc<DevService>,
    pub(crate) parser: Arc<StatementParser>,
    pub(crate) clocks: Mutex<HashMap<(SocketAddr, String), Weak<Clock>>>,
}

/// Parses each statement a client prepares: the first of its SQL, prepared by the engine once the hooks have seen it; one the engine does not answer is refused.
pub(crate) struct StatementParser {
    pub(crate) service: Arc<DevService>,
}

/// When the rows of a statement must end: `deadline`, `limit` after its statement or its portal's latest `Execute` started.
pub(crate) struct Clock {
    pub(crate) limit: Duration,
    pub(crate) deadline: Mutex<Instant>,
}

#[async_trait]
impl SimpleQueryHandler for TimedQueries {
    /// Answers `query` as pgwire does, an empty one and a cancelled one included, then ends any pipeline an unsynced `Execute` left marked, as the end of PostgreSQL 17's implicit transaction clears `XACT_FLAGS_PIPELINING`.
    async fn on_query<C>(&self, client: &mut C, query: Query) -> PgWireResult<()>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore,
        C::Error: Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let answered: PgWireResult<()> = self._on_query(client, query).await;
        client.metadata_mut().remove(PIPELINING_METADATA);
        answered
    }

    /// Answers each statement of `query` in turn, the statements of a query of several in one implicit block.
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
        *client.metadata_mut() = started_message(std::mem::take(client.metadata_mut()));
        let statements: Vec<Statement> = match parse_statements(query) {
            Ok(statements) => statements,
            Err(error) => {
                for hook in &self.service.hooks {
                    if let Some(response) = hook.handle_query(query, client).await {
                        response?;
                    }
                }
                return Err(refused(error));
            }
        };
        if statements.is_empty() {
            return Ok(vec![Response::EmptyQuery]);
        }
        let implicit: bool = statements.len() > 1;
        let mut responses: Vec<Response> = Vec::with_capacity(statements.len());
        let mut failed: Option<PgWireError> = None;
        for statement in &statements {
            let started: Instant = Instant::now();
            if implicit {
                *client.metadata_mut() =
                    setting_frames::begun(std::mem::take(client.metadata_mut()));
            }
            let response: PgWireResult<Response> = match session_statement(statement) {
                Some(session) => {
                    self.service
                        .session_response(&session, statement.text(), None, client)
                        .await
                }
                None => {
                    within(limit(client), async {
                        let response: Response =
                            self.service.query_response(statement, client).await?;
                        match implicit {
                            true => whole(response).await,
                            false => Ok(response),
                        }
                    })
                    .await
                }
            };
            match response {
                Ok(response) => {
                    let status: TransactionStatus = match &response {
                        Response::TransactionStart(_) => {
                            client.transaction_status().to_in_transaction_state()
                        }
                        Response::TransactionEnd(_) => TransactionStatus::Idle,
                        _ => client.transaction_status(),
                    };
                    client.set_transaction_status(status);
                    responses.push(self.delivered(response, client, started, implicit));
                }
                Err(error) => {
                    failed = Some(error);
                    break;
                }
            }
        }
        if implicit {
            let before: Vec<(String, String)> = reported_settings(client.metadata());
            *client.metadata_mut() = setting_frames::implicit_ended(
                std::mem::take(client.metadata_mut()),
                failed.is_none(),
            );
            for (name, value) in reported_settings(client.metadata()) {
                if !before.contains(&(name.clone(), value.clone())) {
                    client
                        .send(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                            name, value,
                        )))
                        .await?;
                }
            }
        }
        match failed {
            Some(error) => Err(error),
            None => Ok(responses),
        }
    }
}

impl TimedQueries {
    /// `response`, a statement's answer that `started` computing then, as the client reads it: its text written as PostgreSQL writes it, and its rows ending at the client's `statement_timeout` counted from then, unless they are already `whole`.
    fn delivered(
        &self,
        response: Response,
        client: &(impl ClientInfo + ?Sized),
        started: Instant,
        whole: bool,
    ) -> Response {
        let response: Response = postgres_text(response, float_digits(client));
        match (limit(client), whole) {
            (Some(limit), false) => bounded(
                response,
                Arc::new(Clock {
                    limit,
                    deadline: Mutex::new(started + limit),
                }),
            ),
            _ => response,
        }
    }
}

/// `response` with its rows, when it has rows, read now, so an error computing one fails its statement before the next statement of the query runs, as PostgreSQL's implicit block stops at it.
async fn whole(mut response: Response) -> PgWireResult<Response> {
    let Response::Query(query) = &mut response else {
        return Ok(response);
    };
    let rows: SendableRowStream =
        std::mem::replace(&mut query.data_rows, Box::pin(futures::stream::empty()));
    let rows: Vec<DataRow> = rows.try_collect().await?;
    query.data_rows = Box::pin(futures::stream::iter(rows.into_iter().map(Ok)));
    Ok(response)
}

#[async_trait]
impl ExtendedQueryHandler for TimedStatements {
    type Statement = Prepared;
    type QueryParser = StatementParser;

    fn query_parser(&self) -> Arc<Self::QueryParser> {
        Arc::clone(&self.parser)
    }

    /// Prepares the statement of `message` as pgwire does, and notes its name among the connection's prepared statements, which `DEALLOCATE ALL` drops.
    async fn on_parse<C>(&self, client: &mut C, message: Parse) -> PgWireResult<()>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore<Statement = Self::Statement>,
        C::Error: Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let name: String = message.name.clone().unwrap_or_default();
        match StoredStatement::parse(client, &message, Arc::clone(&self.parser)).await? {
            Some(statement) => client.portal_store().put_statement(Arc::new(statement)),
            None => client.portal_store().put_empty_statement(&name),
        }
        if !name.is_empty() {
            let metadata: &mut HashMap<String, String> = client.metadata_mut();
            let names: String = noted_statement(metadata.get(STATEMENT_NAMES_METADATA), &name);
            metadata.insert(STATEMENT_NAMES_METADATA.to_owned(), names);
        }
        client
            .send(PgWireBackendMessage::ParseComplete(ParseComplete::new()))
            .await?;
        Ok(())
    }

    /// Closes the statement or portal `message` names as pgwire does, and drops a closed statement's name from those `DEALLOCATE ALL` drops.
    async fn on_close<C>(&self, client: &mut C, message: Close) -> PgWireResult<()>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore<Statement = Self::Statement>,
        C::Error: Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        let name: &str = message.name.as_deref().unwrap_or(DEFAULT_NAME);
        match message.target_type {
            TARGET_TYPE_BYTE_STATEMENT => {
                client.portal_store().rm_statement(name);
                let metadata: &mut HashMap<String, String> = client.metadata_mut();
                if let Some(names) = metadata.get(STATEMENT_NAMES_METADATA) {
                    let left: String = unnoted_statement(names, name);
                    metadata.insert(STATEMENT_NAMES_METADATA.to_owned(), left);
                }
            }
            TARGET_TYPE_BYTE_PORTAL => client.portal_store().rm_portal(name),
            _ => {}
        }
        client
            .send(PgWireBackendMessage::CloseComplete(CloseComplete::new()))
            .await?;
        Ok(())
    }

    /// Executes the portal `message` names with its statement's deadline started, then marks the connection as pipelining until its `Sync`, as PostgreSQL 17's `XACT_FLAGS_PIPELINING` does, except after `BEGIN`, `COMMIT` or `ROLLBACK`, which clear the mark.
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
            *clock.deadline.lock().map_err(|_| locked())? = Instant::now() + clock.limit;
        }
        let controls_transaction: bool =
            client
                .portal_store()
                .get_portal(&key.1)
                .is_some_and(|entry| {
                    entry.value().is_some_and(|portal| {
                        matches!(
                            portal.statement.statement.session,
                            Some((
                                SessionStatement::Begin
                                    | SessionStatement::Commit
                                    | SessionStatement::Rollback,
                                _
                            ))
                        )
                    })
                });
        let executed: PgWireResult<()> = self._on_execute(client, message).await;
        match controls_transaction {
            true => client.metadata_mut().remove(PIPELINING_METADATA),
            false => client
                .metadata_mut()
                .insert(PIPELINING_METADATA.to_owned(), String::new()),
        };
        executed
    }

    /// Ends the pipeline as pgwire does, dropping the unnamed portal and sending `ReadyForQuery`, and clears the mark `on_execute` leaves, so the next pipeline starts unmarked.
    async fn on_sync<C>(&self, client: &mut C, _message: PgSync) -> PgWireResult<()>
    where
        C: ClientInfo
            + ClientPortalStore
            + futures::Sink<PgWireBackendMessage>
            + Unpin
            + Send
            + Sync,
        C::PortalStore: PortalStore<Statement = Self::Statement>,
        C::Error: Debug,
        PgWireError: From<<C as futures::Sink<PgWireBackendMessage>>::Error>,
    {
        client.metadata_mut().remove(PIPELINING_METADATA);
        client.portal_store().rm_portal(DEFAULT_NAME);
        client
            .send(PgWireBackendMessage::ReadyForQuery(ReadyForQuery::new(
                client.transaction_status(),
            )))
            .await?;
        client.flush().await?;
        Ok(())
    }

    async fn do_query<C>(
        &self,
        client: &mut C,
        portal: &Portal<Self::Statement>,
        _max_rows: usize,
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
        let Prepared {
            sql,
            engine,
            session,
            settings,
            ..
        } = &portal.statement.statement;
        if engine.is_none() && session.is_none() {
            return Ok(Response::EmptyQuery);
        }
        *client.metadata_mut() = started_message(std::mem::take(client.metadata_mut()));
        if let Some((statement, _)) = session {
            let response: Response = self
                .service
                .session_response(statement, sql, Some(&[]), client)
                .await?;
            return Ok(postgres_text(response, float_digits(client)));
        }
        let Some(engine) = engine else {
            return Ok(Response::EmptyQuery);
        };
        if let Ok(mut slot) = settings.lock() {
            *slot = Arc::new(client.metadata().clone());
        }
        let digits: i8 = float_digits(client);
        let session: Session = engine_session(client);
        let limit: Option<Duration> = limit(client);
        let clock: Option<Arc<Clock>> = limit.map(|limit| {
            Arc::new(Clock {
                limit,
                deadline: Mutex::new(Instant::now() + limit),
            })
        });
        let response: Response = within(limit, async {
            let values: Vec<Value> = engine_parameters(portal, engine, &session)?;
            let texts: Vec<Option<String>> = parameter_texts(&values, &session);
            for hook in &self.service.hooks {
                if let Some(response) = hook.handle_execute(sql, &texts, client).await {
                    return response;
                }
            }
            engine_response(engine, &values, &portal.result_column_format, &session).await
        })
        .await?;
        let response: Response = postgres_text(response, digits);
        let Some(clock) = clock else {
            return Ok(response);
        };
        let mut clocks = self.clocks.lock().map_err(|_| locked())?;
        clocks.retain(|_, clock: &mut Weak<Clock>| clock.strong_count() > 0);
        clocks.insert(
            (client.socket_addr(), portal.name.clone()),
            Arc::downgrade(&clock),
        );
        Ok(bounded(response, clock))
    }
}

#[async_trait]
impl QueryParser for StatementParser {
    type Statement = Prepared;

    async fn parse_sql<C>(
        &self,
        client: &C,
        sql: &str,
        types: &[Option<Type>],
    ) -> PgWireResult<Option<Self::Statement>>
    where
        C: ClientInfo + Unpin + Send + Sync,
    {
        let first: Option<Statement> = match parse_statements(sql) {
            Ok(statements) => statements.into_iter().next(),
            Err(error) => {
                for hook in &self.service.hooks {
                    if let Some(failure) = hook.handle_parse(sql, client).await {
                        return Err(failure);
                    }
                }
                return Err(refused(error));
            }
        };
        let Some(first) = first else {
            return Ok(None);
        };
        let relations: CatalogRelations = engine_relations(client, &self.service);
        let session: Option<SessionStatement> = session_statement(&first);
        let parse_session: Session = engine_parse_session(client);
        let engine: PgWireResult<Option<Arc<sqlmetric_engine::Prepared>>> = match &session {
            Some(SessionStatement::Declare { query, .. }) => {
                engine_prepared(query, &[], &parse_session, &relations)
                    .and_then(|prepared| prepared.map(|_| None).ok_or_else(unanswered))
            }
            Some(_) => Ok(None),
            None => engine_prepared(&first, types, &parse_session, &relations)
                .and_then(|prepared| prepared.map(Some).ok_or_else(unanswered)),
        };
        for hook in &self.service.hooks {
            if let Some(failure) = hook.handle_parse(first.text(), client).await {
                return Err(failure);
            }
        }
        let engine: Option<Arc<sqlmetric_engine::Prepared>> = engine?;
        let session: Option<(SessionStatement, Vec<FieldInfo>)> = session.map(|session| {
            let fields: Vec<FieldInfo> = match &session {
                SessionStatement::Show { name } => shown_fields(shown_column(name, client)),
                _ => Vec::new(),
            };
            (session, fields)
        });
        Ok(Some(Prepared {
            sql: first.text().to_owned(),
            engine,
            session,
            settings: relations.settings,
            cursor: Vec::new(),
        }))
    }

    fn get_parameter_types(&self, statement: &Self::Statement) -> PgWireResult<Vec<Type>> {
        Ok(statement
            .engine
            .as_deref()
            .map(engine_parameter_types)
            .unwrap_or_default())
    }

    fn get_result_schema(
        &self,
        statement: &Self::Statement,
        column_format: Option<&Format>,
    ) -> PgWireResult<Vec<FieldInfo>> {
        Ok(match (&statement.session, &statement.engine) {
            (Some((_, fields)), _) => fields.clone(),
            (None, Some(engine)) => {
                engine_fields(engine, column_format.unwrap_or(&Format::UnifiedText))
            }
            (None, None) => statement.cursor.clone(),
        })
    }
}

/// The answer `work` gives, or PostgreSQL's timeout error once it outlasts `limit`, when there is one.
async fn within<T>(
    limit: Option<Duration>,
    work: impl Future<Output = PgWireResult<T>>,
) -> PgWireResult<T> {
    match limit {
        Some(limit) => timeout(limit, work).await.map_err(|_| timed_out())?,
        None => work.await,
    }
}

/// The client's `statement_timeout`; none when it has none, or 0, which turns it off, or kept no number of milliseconds.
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
                Ok(deadline) => *deadline,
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
