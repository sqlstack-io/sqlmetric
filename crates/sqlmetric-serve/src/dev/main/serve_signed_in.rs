//! `serve_signed_in`: run the server that signs clients in.

use std::fs::File;
use std::sync::{Arc, RwLock};

use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::connected::follow::follow;
use crate::dev::_helpers::mcp::access_tokens::AccessTokens;
use crate::dev::_helpers::mcp::listener::accept_http;
use crate::dev::_helpers::mcp::routes::HttpService;
use crate::dev::_helpers::postgres::server::{accept_clients, dev_handlers};
use crate::dev::_helpers::postgres::sign_in::SignIn;
use crate::dev::errors::ServeError;
use crate::dev::models::{ContextCatalogs, ViewCatalog};
use crate::dev::models::{Following, OAuth};
use crate::dev::models::{Listening, ServeSession};
use crate::dev::types::Served;

/// Serves `session` over MCP at `/mcp` on the HTTP address `listening` names, and over the Postgres wire protocol on the wire address it names, each when named, until the process stops. Each client signs in with its token, as an HTTP bearer token or as its wire password, which is refused with 401 or 28P01 unless its SHA-256 is a caller's, and then reads that caller's views only; over HTTP, when `oauth` is given, an access token its issuer signed signs in the caller its claims name, reading the views of its claims' context, and the protected resource metadata names the issuer. Over TLS, a wire client that connects without it is refused with 28000 before it sends a token. Each statement wire clients send is appended to `query_log` when given, without their tokens, and each result cache problem is passed to `report`. With `following`, the project is read again from its SQLBuild server as `follow` does, and requests after it changes read its new views, each change and failed read passed to `notify`; fails when an address cannot be bound.
pub async fn serve_signed_in(
    session: ServeSession,
    (listening, query_log): (Listening, Option<File>),
    (oauth, following): (Option<OAuth>, Option<Following>),
    (mut report, mut notify): (impl FnMut(&CacheError), impl FnMut(&str)),
) -> Result<(), ServeError> {
    let ServeSession {
        mut problems,
        generation,
        ..
    } = session;
    let empty: ViewCatalog = empty_catalog(&generation.catalogs);
    let served: Served = Arc::new(RwLock::new(Arc::new(generation)));
    let sign_in: Arc<SignIn> = Arc::new(SignIn {
        served,
        tls: listening.tls.is_some(),
    });
    let (sender, mut notes) = tokio::sync::mpsc::unbounded_channel::<String>();
    if let Some(following) = following {
        tokio::spawn(follow(following, (Arc::clone(&sign_in), sender)));
    }
    let mut answering_http = None;
    if let Some((http_address, http_tls)) = listening.http {
        let access_tokens: Option<Box<AccessTokens>> = match oauth {
            Some(oauth) => Some(Box::new(AccessTokens::new(oauth).map_err(ServeError::Tls)?)),
            None => None,
        };
        let service: Arc<HttpService> = Arc::new(HttpService::SignedIn {
            sign_in: Arc::clone(&sign_in),
            access_tokens,
        });
        let http: TcpListener = TcpListener::bind(http_address).await?;
        answering_http = Some(accept_http(http, http_tls, service));
    }
    let Some(address) = listening.address else {
        let Some(accepting) = answering_http else {
            return Ok(());
        };
        tokio::pin!(accepting);
        loop {
            tokio::select! {
                () = &mut accepting => return Ok(()),
                Some(problem) = problems.recv() => report(&problem),
                Some(note) = notes.recv() => notify(&note),
            }
        }
    };
    if let Some(accepting) = answering_http {
        tokio::spawn(accepting);
    }
    let listener: TcpListener = TcpListener::bind(address).await?;
    let handlers = dev_handlers(empty, query_log, Some(sign_in));
    let accepting = accept_clients(listener, (listening.tls, handlers), problems, report);
    tokio::pin!(accepting);
    loop {
        tokio::select! {
            served = &mut accepting => return served,
            Some(note) = notes.recv() => notify(&note),
        }
    }
}

/// A catalog with no view over the warehouse `catalogs` read, for a client that has not signed in.
fn empty_catalog(catalogs: &ContextCatalogs) -> ViewCatalog {
    let mut readable: SemanticProject = catalogs.project.as_ref().clone();
    readable.views.clear();
    ViewCatalog {
        views: Arc::default(),
        listings: Arc::default(),
        context: QueryContext::default(),
        warehouse: Arc::clone(&catalogs.warehouse),
        readable: Arc::new(readable),
    }
}
