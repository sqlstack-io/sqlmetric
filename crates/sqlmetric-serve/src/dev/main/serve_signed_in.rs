//! `serve_signed_in`: run the server that signs clients in.

use std::fs::File;
use std::sync::Arc;

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::mcp::access_tokens::AccessTokens;
use crate::dev::_helpers::mcp::listener::accept_http;
use crate::dev::_helpers::mcp::routes::HttpService;
use crate::dev::_helpers::postgres::server::{accept_clients, dev_handlers};
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::errors::ServeError;
use crate::dev::models::OAuth;
use crate::dev::models::ViewCatalog;
use crate::dev::models::{Listening, ServeSession};

/// Serves `session` over the Postgres wire protocol where `listening` says, and MCP over HTTP at `/mcp` when it names an HTTP address, until the process stops. Each client signs in with its token, as its password or as an HTTP bearer token, which is refused with 28P01 or 401 unless its SHA-256 is a caller's, and then reads that caller's views only; over HTTP, when `oauth` is given, an access token its issuer signed signs in the caller its claims name, reading the views of its claims' context, and the protected resource metadata names the issuer. Over TLS, a Postgres client that connects without it is refused with 28000 before it sends a token. Each statement Postgres clients send is appended to `query_log` when given, without their tokens, and each result cache problem is passed to `report`; fails when an address cannot be bound.
pub async fn serve_signed_in(
    session: ServeSession,
    (listening, query_log): (Listening, Option<File>),
    oauth: Option<OAuth>,
    report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let ServeSession {
        callers,
        problems,
        context_catalogs,
        ..
    } = session;
    let sign_in: Arc<SignIn> = Arc::new(SignIn {
        callers,
        tls: listening.tls.is_some(),
    });
    if let Some((address, tls)) = listening.http {
        let access_tokens: Option<AccessTokens> = match oauth {
            Some(oauth) => Some(AccessTokens::new(oauth).map_err(ServeError::Tls)?),
            None => None,
        };
        let service: Arc<HttpService> = Arc::new(HttpService {
            sign_in: Arc::clone(&sign_in),
            access_tokens,
            catalogs: context_catalogs,
        });
        let http: TcpListener = TcpListener::bind(address).await?;
        tokio::spawn(accept_http(http, tls, service));
    }
    let listener: TcpListener = TcpListener::bind(listening.address).await?;
    let handlers = dev_handlers(empty_catalog(), query_log, Some(sign_in));
    accept_clients(listener, (listening.tls, handlers), problems, report).await
}

/// A catalog with no view, for a client that has not signed in.
fn empty_catalog() -> ViewCatalog {
    ViewCatalog {
        views: std::sync::Arc::default(),
        listings: std::sync::Arc::default(),
    }
}
