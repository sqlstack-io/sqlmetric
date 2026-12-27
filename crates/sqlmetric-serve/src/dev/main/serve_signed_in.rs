//! `serve_signed_in`: run the server that signs clients in.

use std::fs::File;

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::postgres::server::{accept_clients, dev_handlers};
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::errors::ServeError;
use crate::dev::models::ViewCatalog;
use crate::dev::models::{Listening, ServeSession};

/// Serves `session` over the Postgres wire protocol where `listening` says, until the process stops. Each client signs in with its token as its password, which is refused with 28P01 unless its SHA-256 is a caller's, and then reads that caller's views only; over TLS, a client that connects without it is refused with 28000 before it sends a token. Each statement clients send is appended to `query_log` when given, without their tokens, and each result cache problem is passed to `report`; fails when the address cannot be bound.
pub async fn serve_signed_in(
    session: ServeSession,
    (listening, query_log): (Listening, Option<File>),
    report: impl FnMut(&CacheError),
) -> Result<(), ServeError> {
    let ServeSession {
        callers, problems, ..
    } = session;
    let sign_in: SignIn = SignIn {
        callers,
        tls: listening.tls.is_some(),
    };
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
