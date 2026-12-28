//! `QueryHook`: a step that may answer a client's statement before the engine does, as the query log, the settings, cursors and transactions do, and `HookClient`, the connection it answers on. Adapted from datafusion-postgres 0.19's hooks.

use async_trait::async_trait;
use futures::{Sink, SinkExt};
use pgwire::api::results::{FieldInfo, Response};
use pgwire::api::store::{MemPortalStore, PortalStore};
use pgwire::api::{ClientInfo, ClientPortalStore};
use pgwire::error::{PgWireError, PgWireResult};
use pgwire::messages::PgWireBackendMessage;
use sqlmetric_engine::SessionStatement;

use crate::dev::types::SettingsSlot;

/// A prepared statement as dev keeps it. An empty query, and a cursor, has none of its parts.
#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    /// Its SQL.
    pub(crate) sql: String,
    /// The engine's preparation, when it is a query.
    pub(crate) engine: Option<std::sync::Arc<sqlmetric_engine::Prepared>>,
    /// The session statement it is, with the columns it answers, when it sets up the session.
    pub(crate) session: Option<(SessionStatement, Vec<FieldInfo>)>,
    /// The settings the engine's preparation reads, which each `Execute` replaces with the connection's.
    pub(crate) settings: SettingsSlot,
    /// The columns of a cursor's rows, when it is the statement a `DECLARE` keeps its cursor under, which a `Describe` of the cursor's portal answers, as PostgreSQL describes a cursor; empty otherwise.
    pub(crate) cursor: Vec<FieldInfo>,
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

/// A step a client's statement passes before the engine answers it; the first hook to answer it answers the client. Each statement passes the hooks, a statement the engine refuses included, so the query log records it and a failed transaction refuses it first.
#[async_trait]
pub(crate) trait QueryHook: Send + Sync {
    /// The answer to a query, `sql` as the client wrote it, sent as a simple query, when this hook answers it first.
    async fn handle_query(
        &self,
        _sql: &str,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }

    /// The error that stops a client preparing a statement, `sql` as the client wrote it, when this hook raises one.
    async fn handle_parse(
        &self,
        _sql: &str,
        _client: &(dyn ClientInfo + Send + Sync),
    ) -> Option<PgWireError> {
        None
    }

    /// The answer to a prepared query, `sql` as the client wrote it bound to `params`, each as its text or NULL, when this hook answers it first.
    async fn handle_execute(
        &self,
        _sql: &str,
        _params: &[Option<String>],
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }

    /// The answer to `statement`, a session statement, `sql` as the client wrote it, sent as a simple query, or as a prepared statement's `Execute` bound to `params`, when this hook answers it.
    async fn handle_session_statement(
        &self,
        _statement: &SessionStatement,
        _sql: &str,
        _params: Option<&[Option<String>]>,
        _client: &mut dyn HookClient,
    ) -> Option<PgWireResult<Response>> {
        None
    }
}
