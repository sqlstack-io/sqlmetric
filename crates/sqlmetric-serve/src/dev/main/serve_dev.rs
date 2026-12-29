//! `serve_dev`: run the local server.

use std::fs::File;
use std::sync::Arc;

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::mcp::listener::accept_http;
use crate::dev::_helpers::mcp::routes::HttpService;
use crate::dev::_helpers::postgres::server::{accept_clients, dev_handlers};
use crate::dev::constants::DEV_HOST;
use crate::dev::errors::ServeError;
use crate::dev::models::{DevDoor, DevSession, HttpCaller};

/// Answers `session` on 127.0.0.1 at `port`, signing nobody in, until the process stops, passing each result cache problem to `report`; fails when the port cannot be bound. Over MCP, only a request whose `Host`, and `Origin` when there is one, are loopback names is answered, so a page a browser loads from elsewhere cannot reach it. Over the wire, a connection that fails ends alone; a connection that cannot be accepted, as when no file descriptor is left, is retried after `ACCEPT_RETRY`.
pub async fn serve_dev(
    session: DevSession,
    (port, door): (u16, DevDoor),
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let DevSession {
        mut problems,
        catalog,
        project,
        ..
    } = session;
    let listener: TcpListener = TcpListener::bind((DEV_HOST, port)).await?;
    let query_log: Option<File> = match door {
        DevDoor::Postgres(query_log) => query_log,
        DevDoor::Mcp => {
            let caller: HttpCaller = HttpCaller { catalog, project };
            let accepting = accept_http(listener, None, Arc::new(HttpService::Local(caller)));
            tokio::pin!(accepting);
            loop {
                tokio::select! {
                    () = &mut accepting => return Ok(()),
                    Some(problem) = problems.recv() => report(&problem),
                }
            }
        }
    };
    let handlers = dev_handlers(catalog, query_log, None);
    accept_clients(listener, (None, handlers), problems, report).await
}
