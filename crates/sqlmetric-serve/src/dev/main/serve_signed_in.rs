//! `serve_signed_in`: run the server that signs clients in.

use std::sync::{Arc, RwLock};

use tokio::net::TcpListener;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::connected::follow::follow;
use crate::dev::_helpers::mcp::access_tokens::AccessTokens;
use crate::dev::_helpers::mcp::listener::accept_http;
use crate::dev::_helpers::mcp::routes::HttpService;
use crate::dev::_helpers::signing::sign_in::SignIn;
use crate::dev::errors::ServeError;
use crate::dev::models::{Following, OAuth};
use crate::dev::models::{Listening, ServeSession};
use crate::dev::types::Served;

/// Answers MCP clients at `/mcp` over HTTP where `listening` says, over TLS when it has an identity, until the process stops. Each request signs in with a bearer token, refused with 401 unless its SHA-256 is a caller's, and then reads that caller's views only; when `oauth` is given, an access token its issuer signed signs in the caller its claims name, reading the views of its claims' context, and the protected resource metadata names the issuer. Each result cache problem is passed to `report`. With `following`, the project is read again from its SQLBuild server as `follow` does, and requests after it changes read its new views, each change and failed read passed to `notify`; fails when the address cannot be bound.
pub async fn serve_signed_in(
    session: ServeSession,
    listening: Listening,
    (oauth, following): (Option<OAuth>, Option<Following>),
    (mut report, mut notify): (impl FnMut(&CacheError), impl FnMut(&str)),
) -> Result<(), ServeError> {
    let ServeSession {
        mut problems,
        generation,
        ..
    } = session;
    let served: Served = Arc::new(RwLock::new(Arc::new(generation)));
    let sign_in: Arc<SignIn> = Arc::new(SignIn { served });
    let (sender, mut notes) = tokio::sync::mpsc::unbounded_channel::<String>();
    if let Some(following) = following {
        tokio::spawn(follow(following, (Arc::clone(&sign_in), sender)));
    }
    let access_tokens: Option<AccessTokens> = match oauth {
        Some(oauth) => Some(AccessTokens::new(oauth).map_err(ServeError::Tls)?),
        None => None,
    };
    let service: Arc<HttpService> = Arc::new(HttpService::SignedIn {
        sign_in,
        access_tokens,
    });
    let listener: TcpListener = TcpListener::bind(listening.http).await?;
    let accepting = accept_http(listener, listening.tls, service);
    tokio::pin!(accepting);
    loop {
        tokio::select! {
            () = &mut accepting => return Ok(()),
            Some(problem) = problems.recv() => report(&problem),
            Some(note) = notes.recv() => notify(&note),
        }
    }
}
