//! `serve_dev`: run the local server.

use std::sync::Arc;

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::mcp::listener::accept_http;
use crate::dev::_helpers::mcp::routes::HttpService;
use crate::dev::constants::DEV_HOST;
use crate::dev::errors::ServeError;
use crate::dev::models::{DevSession, HttpCaller};

/// Answers MCP clients at `/mcp` over HTTP on 127.0.0.1 at `port` from `session`, signing nobody in, until the process stops: only a request whose `Host`, and `Origin` when there is one, are loopback names is answered, so a page a browser loads from elsewhere cannot reach it. Each result cache problem is passed to `report`; fails when the port cannot be bound.
pub async fn serve_dev(
    session: DevSession,
    port: u16,
    mut report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let DevSession {
        mut problems,
        catalog,
        ..
    } = session;
    let listener: TcpListener = TcpListener::bind((DEV_HOST, port)).await?;
    let caller: HttpCaller = HttpCaller {
        project: Arc::clone(&catalog.project),
        catalog,
    };
    let accepting = accept_http(listener, None, Arc::new(HttpService::Local(caller)));
    tokio::pin!(accepting);
    loop {
        tokio::select! {
            () = &mut accepting => return Ok(()),
            Some(problem) = problems.recv() => report(&problem),
        }
    }
}
