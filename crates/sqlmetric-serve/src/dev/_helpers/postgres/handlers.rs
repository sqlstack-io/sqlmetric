//! `DevHandlers`: how dev answers a Postgres client. `TimedQueries` and `TimedStatements` pass each statement through the hooks, then plan and run it in DataFusion, with each statement's `statement_timeout` bounding the whole statement, its rows included, as PostgreSQL bounds it; their text values are written as PostgreSQL writes them (`wire_text`). Adapted from datafusion-postgres 0.19's handlers.

use std::collections::{HashMap, VecDeque};
use std::fmt::Debug;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use async_trait::async_trait;
use datafusion::common::{DFSchema, ParamValues};
use datafusion::error::DataFusionError;
use datafusion::logical_expr::{EmptyRelation, LogicalPlan};
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as DataFusionStatement;
use datafusion::sql::sqlparser::ast::Statement;
use futures::{Sink, SinkExt, StreamExt};
use pgwire::api::DEFAULT_NAME;
use pgwire::api::auth::StartupHandler;
use pgwire::api::auth::noop::NoopStartupHandler;
use pgwire::api::cancel::{CancelHandler, DefaultCancelHandler};
use pgwire::api::portal::{Format, Portal};
use pgwire::api::query::{ExtendedQueryHandler, SimpleQueryHandler};
use pgwire::api::results::{FieldInfo, Response, SendableRowStream};
use pgwire::api::stmt::QueryParser;
use pgwire::api::store::PortalStore;
use pgwire::api::{ClientInfo, ClientPortalStore, ConnectionManager, PgWireServerHandlers, Type};
use pgwire::error::{ErrorInfo, PgWireError, PgWireResult};
use pgwire::messages::extendedquery::Execute;
use pgwire::messages::startup::ParameterStatus;
use pgwire::messages::{PgWireBackendMessage, PgWireFrontendMessage};
use pgwire::types::format::FormatOptions;
use sqlmetric_engine::{
    SemanticView, Session, SessionStatement, Statement as EngineStatement, Table, Value,
    parse_statements, session_statement,
};
use tokio::time::{Instant, timeout, timeout_at};

use crate::dev::_helpers::postgres::client_parser::ClientParser;
use crate::dev::_helpers::postgres::cursors::declare_engine_cursor;
use crate::dev::_helpers::postgres::engine::{
    engine_cursor_rows, engine_fields, engine_param_values, engine_parameter_types,
    engine_parameters, engine_parse_session, engine_prepared, engine_relations, engine_response,
    engine_session, engine_simple_response, engine_statements,
};
use crate::dev::_helpers::postgres::hooks::{HookClient, Prepared, QueryHook};
use crate::dev::_helpers::postgres::numeric_encoder::{encoded_frame, numeric_fields};
use crate::dev::_helpers::postgres::parameters::{bound_values, wire_types};
use crate::dev::_helpers::postgres::settings::{
    run_with_settings, shown_column, shown_fields, with_session_settings,
};
use crate::dev::_helpers::postgres::sqlstates::sqlstate;
use crate::dev::_helpers::postgres::statement_guard::{bound_refusal, set_returning_plan};
use crate::dev::_helpers::postgres::transactions::{
    fallback_transaction, followed_transaction, started_message,
};
use crate::dev::_helpers::postgres::wire_text::{float_digits, postgres_text};
use crate::dev::constants::{
    DEFAULT_FLOAT_DIGITS, FEATURE_NOT_SUPPORTED, PARAMETER_SETTINGS, QUERY_CANCELED,
    SERVER_VERSION, SERVER_VERSION_SETTING, STARTUP_SETTING_PREFIX, STATEMENT_TIMED_OUT,
    STATEMENT_TIMEOUT_METADATA, UNANSWERED_PREPARED_CURSOR,
};
use crate::dev::models::CatalogRelations;
use crate::dev::types::SettingsSlot;

/// The handlers dev serves with: queries answered by `queries`, prepared statements by `statements`, clients signed in without authentication, and their statements cancelled through `connections`.
pub(crate) struct DevHandlers {
    pub(crate) queries: Arc<TimedQueries>,
    pub(crate) statements: Arc<TimedStatements>,
    pub(crate) connections: Arc<ConnectionManager>,
}

impl PgWireServerHandlers for DevHandlers {
    fn simple_query_handler(&self) -> Arc<impl SimpleQueryHandler> {
        Arc::clone(&self.queries)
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

/// Signs a client in without authentication, registers its connection in `connections`, so its statements can be cancelled, keeps apart each setting of `PARAMETER_SETTINGS` the client gave, for `RESET` to restore, and reports `SERVER_VERSION`, the PostgreSQL whose catalog dev answers, after pgwire's own report, since clients keep the last one they are sent and choose their catalog queries by it.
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
        let mut startup: Vec<(String, String)> = Vec::new();
        for (name, value) in client.metadata() {
            let setting: String = name.to_lowercase();
            if PARAMETER_SETTINGS.iter().any(|(kept, _)| *kept == setting) {
                startup.push((format!("{STARTUP_SETTING_PREFIX}{setting}"), value.clone()));
            }
        }
        client.metadata_mut().extend(startup);
        client
            .send(PgWireBackendMessage::ParameterStatus(ParameterStatus::new(
                SERVER_VERSION_SETTING.to_string(),
                SERVER_VERSION.to_string(),
            )))
            .await?;
        Ok(())
    }
}

/// What every statement is answered from: `context`, which plans and runs it, `hooks`, which may answer it first, in order, and `parser`, which reads it in the forms DataFusion plans.
pub(crate) struct DevService {
    pub(crate) context: Arc<SessionContext>,
    pub(crate) hooks: Vec<Arc<dyn QueryHook>>,
    pub(crate) parser: Arc<ClientParser>,
    /// The semantic views the engine reads.
    pub(crate) views: Arc<HashMap<String, Arc<SemanticView>>>,
    /// `pg_class`, `pg_attribute` and `pg_tables` as the engine reads them.
    pub(crate) listings: Arc<HashMap<String, Arc<Table>>>,
}

impl DevService {
    /// The hooks a statement passes: all of them, except those that only guard DataFusion when `engine_answers`.
    fn hooks_for(&self, engine_answers: bool) -> impl Iterator<Item = &Arc<dyn QueryHook>> {
        self.hooks
            .iter()
            .filter(move |hook| !(engine_answers && hook.guards_datafusion()))
    }

    /// The answer to `statement`, a session statement SQLBabel read, `sql` as the client wrote it, sent as a simple query, or as a prepared statement's `Execute` bound to `params`, after its transaction clock is moved (`followed_transaction`): the first hook's, but for the guard, which only keeps DataFusion from answering wrongly, else, for a `DECLARE`, a cursor over the engine's rows, each float in its shortest form so a `FETCH` rounds it once for the setting then, within the client's `statement_timeout`. An error computing the cursor's rows is raised at its first `FETCH` (`engine_cursor_rows`). None when no hook answers it, or the engine does not answer a `DECLARE`'s query, which is then left whole to the fallback before any hook sees it.
    async fn session_response(
        &self,
        statement: &SessionStatement,
        sql: &str,
        params: Option<&ParamValues>,
        client: &mut (dyn HookClient + Send + Sync),
    ) -> PgWireResult<Option<Response>> {
        let session: Session = engine_session(&*client);
        let declared: Option<PgWireResult<Response>> = match statement {
            SessionStatement::Declare { query, .. } => {
                match engine_prepared(
                    Some(query),
                    &[],
                    &session,
                    &engine_relations(client.metadata(), self),
                ) {
                    Ok(None) => return Ok(None),
                    Ok(Some(prepared)) => {
                        let shortest: Session = Session {
                            extra_float_digits: DEFAULT_FLOAT_DIGITS,
                            ..session
                        };
                        Some(
                            within(limit(&*client), engine_cursor_rows(&prepared, &shortest)).await,
                        )
                    }
                    Err(error) => Some(Err(error)),
                }
            }
            _ => None,
        };
        *client.metadata_mut() =
            followed_transaction(Some(statement), std::mem::take(client.metadata_mut()));
        within(limit(&*client), async {
            for hook in self.hooks_for(true) {
                if let Some(response) = hook
                    .handle_session_statement(statement, sql, params, client)
                    .await
                {
                    return response.map(Some);
                }
            }
            let (SessionStatement::Declare { name, .. }, Some(rows)) = (statement, declared) else {
                return Ok(None);
            };
            declare_engine_cursor(&*client, name, sql, rows?)
                .await
                .map(Some)
        })
        .await
        .map_err(postgres_error)
    }

    /// The statements of `sql`, read by `parser`.
    async fn statements(&self, sql: &str) -> PgWireResult<Vec<Statement>> {
        self.parser
            .parse(sql)
            .await
            .map_err(|error| PgWireError::ApiError(Box::new(error)))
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

/// Parses each statement a client prepares: the first of its SQL, planned by the first hook that plans it, else by DataFusion.
pub(crate) struct StatementParser {
    pub(crate) service: Arc<DevService>,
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
        let mut work: VecDeque<Work> = match parse_statements(query) {
            Some(statements) => statements.into_iter().map(Work::Engine).collect(),
            None => self
                .service
                .statements(query)
                .await?
                .into_iter()
                .map(|statement| Work::Fallback(Box::new(statement)))
                .collect(),
        };
        if work.is_empty() {
            return Ok(vec![Response::EmptyQuery]);
        }
        let mut responses: Vec<Response> = Vec::with_capacity(work.len());
        *client.metadata_mut() = started_message(std::mem::take(client.metadata_mut()));
        while let Some(next) = work.pop_front() {
            let statement: Statement = match next {
                Work::Engine(engine) => {
                    if let Some(session) = session_statement(&engine)
                        && let Some(response) = self
                            .service
                            .session_response(&session, engine.text(), None, client)
                            .await?
                    {
                        responses.push(self.delivered(response, client));
                        continue;
                    }
                    let answered: Option<Response> = within(limit(client), async {
                        let session: Session = engine_session(client);
                        let prepared: PgWireResult<Arc<sqlmetric_engine::Prepared>> =
                            match engine_prepared(
                                Some(&engine),
                                &[],
                                &session,
                                &engine_relations(client.metadata(), &self.service),
                            ) {
                                Ok(None) => return Ok(None),
                                Ok(Some(prepared)) => Ok(prepared),
                                Err(error) => Err(error),
                            };
                        for hook in &self.service.hooks {
                            if let Some(response) =
                                hook.handle_engine_query(engine.text(), client).await
                            {
                                return response.map(Some);
                            }
                        }
                        let prepared: Arc<sqlmetric_engine::Prepared> = prepared?;
                        engine_simple_response(&prepared, &session).await.map(Some)
                    })
                    .await
                    .map_err(postgres_error)?;
                    if let Some(response) = answered {
                        responses.push(self.delivered(response, client));
                        continue;
                    }
                    let mut fallback = self.service.statements(engine.text()).await?.into_iter();
                    let Some(first) = fallback.next() else {
                        continue;
                    };
                    for statement in fallback.rev() {
                        work.push_front(Work::Fallback(Box::new(statement)));
                    }
                    first
                }
                Work::Fallback(statement) => *statement,
            };
            *client.metadata_mut() = followed_transaction(
                fallback_transaction(&statement).as_ref(),
                std::mem::take(client.metadata_mut()),
            );
            let response: Response = within(limit(client), async {
                for hook in self.service.hooks_for(false) {
                    if let Some(response) = hook
                        .handle_simple_query(&statement, &self.service.context, client)
                        .await
                    {
                        return response;
                    }
                }
                let frame = run_with_settings(&self.service.context, &statement, client.metadata())
                    .await
                    .map_err(api_error)?;
                Ok(Response::Query(
                    encoded_frame(frame, &Format::UnifiedText, Some(format_options(client)))
                        .await?,
                ))
            })
            .await
            .map_err(postgres_error)?;
            responses.push(self.delivered(response, client));
        }
        Ok(responses)
    }
}

impl TimedQueries {
    /// `response` as the client reads it: its text written as PostgreSQL writes it, its errors reported with PostgreSQL's SQLSTATE, and its rows ending at the client's `statement_timeout`, counted from its first row.
    fn delivered(&self, response: Response, client: &(impl ClientInfo + ?Sized)) -> Response {
        let response: Response = postgres_text(reported(response), float_digits(client));
        match limit(client) {
            Some(limit) => bounded(
                response,
                Arc::new(Clock {
                    limit,
                    deadline: Mutex::new(None),
                }),
            ),
            None => response,
        }
    }
}

/// A statement of a simple query still to answer: one SQLBabel read, which the engine answers when it can and DataFusion otherwise, or one only the fallback's parser read.
enum Work {
    Engine(EngineStatement),
    Fallback(Box<Statement>),
}

#[async_trait]
impl ExtendedQueryHandler for TimedStatements {
    type Statement = Prepared;
    type QueryParser = StatementParser;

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
            fallback: planned,
            engine,
            session,
            settings,
        } = &portal.statement.statement;
        if planned.is_none() && engine.is_none() && session.is_none() {
            return Ok(Response::EmptyQuery);
        }
        *client.metadata_mut() = started_message(std::mem::take(client.metadata_mut()));
        if let Some((statement, _)) = session {
            let response: Option<Response> = self
                .service
                .session_response(statement, sql, Some(&ParamValues::List(Vec::new())), client)
                .await?;
            let response: Response = response.ok_or_else(|| {
                PgWireError::UserError(Box::new(ErrorInfo::new(
                    "ERROR".to_owned(),
                    FEATURE_NOT_SUPPORTED.to_owned(),
                    UNANSWERED_PREPARED_CURSOR.to_owned(),
                )))
            })?;
            return Ok(postgres_text(reported(response), float_digits(client)));
        }
        if let Some((statement, _)) = planned {
            *client.metadata_mut() = followed_transaction(
                fallback_transaction(statement).as_ref(),
                std::mem::take(client.metadata_mut()),
            );
        }
        if let Ok(mut slot) = settings.lock() {
            *slot = Arc::new(client.metadata().clone());
        }
        let digits: i8 = float_digits(client);
        let session: Session = engine_session(client);
        let limit: Option<Duration> = limit(client);
        let clock: Option<Arc<Clock>> = limit.map(|limit| {
            Arc::new(Clock {
                limit,
                deadline: Mutex::new(Some(Instant::now() + limit)),
            })
        });
        let response: Response = within(limit, async {
            let engine_values: Option<Vec<Value>> = match engine {
                Some(engine) => Some(engine_parameters(portal, engine, &session)?),
                None => None,
            };
            let params: ParamValues = match (&engine_values, planned) {
                (Some(values), _) => engine_param_values(values, &session),
                (None, Some((_, plan))) => bound_values(portal, plan)?,
                (None, None) => return Ok(Response::EmptyQuery),
            };
            match planned {
                Some((statement, plan)) => {
                    for hook in self.service.hooks_for(engine.is_some()) {
                        if let Some(response) = hook
                            .handle_extended_query(
                                statement,
                                plan,
                                &params,
                                &self.service.context,
                                client,
                            )
                            .await
                        {
                            return response;
                        }
                    }
                }
                None => {
                    for hook in &self.service.hooks {
                        if let Some(response) =
                            hook.handle_engine_execute(sql, &params, client).await
                        {
                            return response;
                        }
                    }
                }
            }
            if let (Some(engine), Some(values)) = (engine, &engine_values) {
                return engine_response(engine, values, &portal.result_column_format, &session)
                    .await;
            }
            let Some((_, plan)) = planned else {
                return Ok(Response::EmptyQuery);
            };
            let bound: LogicalPlan = plan
                .clone()
                .replace_params_with_values(&params)
                .and_then(|bound: LogicalPlan| with_session_settings(bound, client.metadata()))
                .map_err(api_error)?;
            if let Some(refusal) =
                bound_refusal(&bound, self.service.context.state().config_options())
            {
                return Err(refusal);
            }
            let optimized: LogicalPlan = self
                .service
                .context
                .state()
                .optimize(&bound)
                .map_err(api_error)?;
            let frame = self
                .service
                .context
                .execute_logical_plan(optimized)
                .await
                .map_err(api_error)?;
            Ok(Response::Query(
                encoded_frame(
                    frame,
                    &portal.result_column_format,
                    Some(format_options(client)),
                )
                .await?,
            ))
        })
        .await
        .map_err(postgres_error)?;
        let response: Response = postgres_text(reported(response), digits);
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
        if let Some(first) =
            parse_statements(sql).and_then(|statements| statements.into_iter().next())
        {
            if let Some(session) = session_statement(&first).filter(|session| {
                let SessionStatement::Declare { query, .. } = session else {
                    return true;
                };
                !matches!(
                    engine_prepared(
                        Some(query),
                        &[],
                        &engine_parse_session(client),
                        &engine_relations(client.metadata(), &self.service),
                    ),
                    Ok(None)
                )
            }) {
                for hook in &self.service.hooks {
                    if let Some(error) = hook.handle_engine_parse(first.text(), client).await {
                        return Err(error);
                    }
                }
                let fields: Vec<FieldInfo> = match &session {
                    SessionStatement::Show { name } => {
                        shown_fields(shown_column(name, client, &self.service.context))
                    }
                    _ => Vec::new(),
                };
                return Ok(Some(Prepared {
                    sql: first.text().to_owned(),
                    fallback: None,
                    engine: None,
                    session: Some((session, fields)),
                    settings: SettingsSlot::default(),
                }));
            }
            let relations: CatalogRelations = engine_relations(client.metadata(), &self.service);
            let engine = engine_prepared(
                Some(&first),
                types,
                &engine_parse_session(client),
                &relations,
            );
            if !matches!(engine, Ok(None)) {
                for hook in &self.service.hooks {
                    if let Some(error) = hook.handle_engine_parse(first.text(), client).await {
                        return Err(error);
                    }
                }
                return Ok(Some(Prepared {
                    sql: first.text().to_owned(),
                    fallback: None,
                    engine: engine?,
                    session: None,
                    settings: relations.settings,
                }));
            }
        }
        let statements: Vec<Statement> = self.service.statements(sql).await?;
        let engine = engine_statements(sql, statements.len())
            .into_iter()
            .next()
            .flatten();
        let Some(statement) = statements.into_iter().next() else {
            return Ok(None);
        };
        let query: String = statement.to_string();
        let relations: CatalogRelations = engine_relations(client.metadata(), &self.service);
        let engine = engine_prepared(
            engine.as_ref(),
            types,
            &engine_parse_session(client),
            &relations,
        );
        for hook in self.service.hooks_for(matches!(engine, Ok(Some(_)))) {
            if let Some(plan) = hook
                .handle_extended_parse_query(&statement, &self.service.context, client)
                .await
            {
                return Ok(Some(Prepared {
                    sql: query,
                    fallback: Some((statement, plan?)),
                    engine: None,
                    session: None,
                    settings: SettingsSlot::default(),
                }));
            }
        }
        let engine = engine?;
        if engine.is_none()
            && let Some(plan) = set_returning_plan(&statement, &self.service.context).await
        {
            return Ok(Some(Prepared {
                sql: query,
                fallback: Some((statement, plan?)),
                engine: None,
                session: None,
                settings: SettingsSlot::default(),
            }));
        }
        let planned = self
            .service
            .context
            .state()
            .statement_to_plan(DataFusionStatement::Statement(Box::new(statement.clone())))
            .await;
        let plan: LogicalPlan = match (planned, &engine) {
            (Ok(plan), _) => plan,
            (Err(_), Some(_)) => LogicalPlan::EmptyRelation(EmptyRelation {
                produce_one_row: false,
                schema: Arc::new(DFSchema::empty()),
            }),
            (Err(error), None) => return Err(api_error(error)),
        };
        Ok(Some(Prepared {
            sql: query,
            fallback: Some((statement, plan)),
            engine,
            session: None,
            settings: relations.settings,
        }))
    }

    fn get_parameter_types(&self, statement: &Self::Statement) -> PgWireResult<Vec<Type>> {
        match (&statement.engine, &statement.fallback) {
            (Some(engine), _) => Ok(engine_parameter_types(engine)),
            (None, Some((_, plan))) => wire_types(plan),
            (None, None) => Ok(Vec::new()),
        }
    }

    fn get_result_schema(
        &self,
        statement: &Self::Statement,
        column_format: Option<&Format>,
    ) -> PgWireResult<Vec<FieldInfo>> {
        match (&statement.session, &statement.engine, &statement.fallback) {
            (Some((_, fields)), _, _) => Ok(fields.clone()),
            (None, Some(engine), _) => Ok(engine_fields(
                engine,
                column_format.unwrap_or(&Format::UnifiedText),
            )),
            (None, None, Some((_, plan)))
                if !matches!(plan, LogicalPlan::Ddl(_) | LogicalPlan::Dml(_)) =>
            {
                let state = self.service.context.state();
                let analyzed: LogicalPlan = state
                    .analyzer()
                    .execute_and_check(plan.clone(), state.config_options(), |_, _| {})
                    .unwrap_or_else(|_| plan.clone());
                numeric_fields(
                    analyzed.schema().as_arrow(),
                    column_format.unwrap_or(&Format::UnifiedText),
                )
            }
            _ => Ok(Vec::new()),
        }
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

/// How the client's settings say its values are written as text.
fn format_options(client: &(impl ClientInfo + ?Sized)) -> Arc<FormatOptions> {
    Arc::new(FormatOptions::from_client_metadata(client.metadata()))
}

/// DataFusion's `error`, as pgwire reports it.
fn api_error(error: DataFusionError) -> PgWireError {
    postgres_error(PgWireError::ApiError(Box::new(error)))
}

/// `error` with PostgreSQL's SQLSTATE and message when `sqlstate` gives one for a cause it carries, such as a division by zero, wherever DataFusion or arrow-pg wrapped it; any other error as it is.
fn postgres_error(error: PgWireError) -> PgWireError {
    let PgWireError::ApiError(cause) = &error else {
        return error;
    };
    let mut current: Option<&(dyn std::error::Error + 'static)> = Some(cause.as_ref());
    while let Some(cause) = current {
        if let Some((code, message)) = sqlstate(cause) {
            return PgWireError::UserError(Box::new(ErrorInfo::new(
                "ERROR".to_owned(),
                code.to_owned(),
                message,
            )));
        }
        current = cause.source();
    }
    error
}

/// `response` with each error its rows meet reported as `postgres_error` reports it.
fn reported(response: Response) -> Response {
    let Response::Query(mut query) = response else {
        return response;
    };
    let rows: SendableRowStream =
        std::mem::replace(&mut query.data_rows, Box::pin(futures::stream::empty()));
    query.data_rows = Box::pin(rows.map(|row| row.map_err(postgres_error)));
    Response::Query(query)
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
