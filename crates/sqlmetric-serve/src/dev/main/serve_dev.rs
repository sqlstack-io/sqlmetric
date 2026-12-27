//! `serve_dev`: run the local server.

use std::fs::File;

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::postgres::server::{accept_clients, dev_handlers};
use crate::dev::constants::DEV_HOST;
use crate::dev::errors::ServeError;
use crate::dev::models::DevSession;

/// Serves `session` over the Postgres wire protocol on 127.0.0.1 at `port`, without signing clients in, until the process stops, appending each statement clients send to `query_log` when given and passing each result cache problem to `report`; fails when the port cannot be bound. A connection that fails ends alone; a connection that cannot be accepted, as when no file descriptor is left, is retried after `ACCEPT_RETRY`.
pub async fn serve_dev(
    session: DevSession,
    (port, query_log): (u16, Option<File>),
    report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let DevSession {
        problems, catalog, ..
    } = session;
    let listener: TcpListener = TcpListener::bind((DEV_HOST, port)).await?;
    let handlers = dev_handlers(catalog, query_log, None);
    accept_clients(listener, (None, handlers), problems, report).await
}
