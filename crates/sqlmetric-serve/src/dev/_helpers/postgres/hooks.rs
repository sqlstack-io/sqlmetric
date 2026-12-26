//! `QueryHook`: a step that may answer a client's statement before DataFusion plans it, as the statement guard, the settings, cursors and transactions do, and `HookClient`, the connection it answers on. Adapted from datafusion-postgres 0.19's hooks.

use async_trait::async_trait;
use datafusion::common::ParamValues;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::ast::Statement;
use futures::{Sink, SinkExt};
use pgwire::api::results::{FieldInfo, Response};
use pgwire::api::store::{MemPortalStore, PortalStore};
use pgwire::api::{ClientInfo, ClientPortalStore};
use pgwire::error::{PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use sqlmetric_engine::SessionStatement;

use crate::dev::types::SettingsSlot;

/// A prepared statement as dev keeps it. An empty query has none of its parts.
#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    /// Its SQL.
    pub(crate) sql: String,
    /// The statement and plan the fallback reads.
    pub(crate) fallback: Option<(Statement, LogicalPlan)>,
    /// The engine's preparation, when the engine answers the rows.
    pub(crate) engine: Option<std::sync::Arc<sqlmetric_engine::Prepared>>,
    /// The session statement it is, with the columns it answers, when it sets up the session.
    pub(crate) session: Option<(SessionStatement, Vec<FieldInfo>)>,
    /// The settings the engine's preparation reads, which each `Execute` replaces with the connection's.
    pub(crate) settings: SettingsSlot,
}

/// The connection a hook answers on: its settings, its open portals and cursors, and the messages it is sent.
#[async_trait]
pub(crate) trait HookClient: ClientInfo + Send + Sync {
    /// The connection's portals, cursors among them; none when its store holds something other than dev's prepared statements, which pgwire never gives dev.
    fn portals(&self) -> Option<&MemPortalStore<Prepared>>;

    /// Sends `message` to the client.
    async fn send_message(&mut self, message: PgWireBackendMessage) -> PgWireResult<()>;
}

#[async_trait]
impl<S> HookClient for S
where
    S: ClientInfo + ClientPortalStore + Sink<PgWireBackendMessage> + Send + Sync + Unpin,
    PgWireError: From<<S as Sink<PgWireBackendMessage>>::Error>,
    S::PortalStore: PortalStore,
{
    fn portals(&self) -> Option<&MemPortalStore<Prepared>> {
        self.portal_store()
            .as_any()
            .downcast_ref::<MemPortalStore<Prepared>>()
    }

    async fn send_message(&mut self, message: PgWireBackendMessage) -> PgWireResult<()> {
        self.send(message).await.map_err(PgWireError::from)
    }
}

/// A step a client's statement passes before DataFusion plans it; the first hook to answer it answers the client.
#[async_trait]
pub(crate) trait QueryHook: Send + Sync {
    /// Whether this hook only keeps DataFusion from answering wrongly, so a statement the engine answers skips it.
    fn guards_datafusion(&self) -> bool {
        false
    }

    /// The answer to a statement the engine answers, `sql` as the client wrote it, sent as a simple query, when this hook answers it first.
    async fn handle_engine_query(
        &self,
        _sql: &str,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }

    /// The error that stops a client preparing a statement the engine answers, `sql` as the client wrote it, when this hook raises one.
    async fn handle_engine_parse(
        &self,
        _sql: &str,
        _client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireError> {
        None
    }

    /// The answer to a prepared statement the engine answers, `sql` as the client wrote it bound to `params`, when this hook answers it first.
    async fn handle_engine_execute(
        &self,
        _sql: &str,
        _params: &ParamValues,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }

    /// The answer to `statement`, a session statement SQLBabel read, `sql` as the client wrote it, sent as a simple query, or as a prepared statement's `Execute` bound to `params`, when this hook answers it.
    async fn handle_session_statement(
        &self,
        _statement: &SessionStatement,
        _sql: &str,
        _params: Option<&ParamValues>,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }

    /// The answer to `statement`, sent as a simple query, when this hook answers it.
    async fn handle_simple_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>>;

    /// The plan of `statement`, as a client prepares it, when this hook plans it.
    async fn handle_extended_parse_query(
        &self,
        statement: &Statement,
        session_context: &SessionContext,
        client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireResult<LogicalPlan>>;

    /// The answer to `statement`, a prepared statement planned as `logical_plan` and bound to `params`, when this hook answers it.
    async fn handle_extended_query(
        &self,
        statement: &Statement,
        logical_plan: &LogicalPlan,
        params: &ParamValues,
        session_context: &SessionContext,
        client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>>;
}
