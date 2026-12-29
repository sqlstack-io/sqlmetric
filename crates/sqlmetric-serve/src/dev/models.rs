//! The servers' sessions, callers and listening addresses, and the views each caller reads.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use jsonwebtoken::jwk::Jwk;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_rustls::TlsAcceptor;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::types::Retype;

/// A session ready to serve: the views it lists, what it left out, and the result cache problems its scans meet.
#[derive(Debug)]
pub struct DevSession {
    /// The views listed, by name.
    pub views: Vec<String>,
    /// Each view or column left out, and why, such as a view whose rls reads a context key not given.
    pub omitted: Vec<String>,
    /// Each problem the result cache meets while answering, such as a full disk; the answer is still given, so these are only reported.
    pub(crate) problems: UnboundedReceiver<CacheError>,
    /// The views it lists, and how their queries are answered.
    pub(crate) catalog: ViewCatalog,
}

/// The semantic views one caller reads, by name, with the columns each lists, and how its queries are answered: planned over `project`, which holds only those views, with `context`, so their rls and default filters apply, and run on `warehouse`.
#[derive(Debug, Clone)]
pub(crate) struct ViewCatalog {
    pub(crate) views: Arc<HashMap<String, Arc<ViewTable>>>,
    pub(crate) project: Arc<SemanticProject>,
    pub(crate) context: QueryContext,
    pub(crate) warehouse: Arc<Warehouse>,
}

/// A caller the tokens file names: the SHA-256 of the token it signs in with, its name, and the context `@@CTX` reads for it. Its `Debug` leaves the hash out.
#[derive(Clone)]
pub struct Caller {
    /// The SHA-256 of the caller's token.
    pub token_sha256: [u8; 32],
    /// The caller's name, which the server prints and logs in place of its token.
    pub name: String,
    /// The caller context its queries are planned with, such as its token's claims.
    pub context: QueryContext,
}

impl std::fmt::Debug for Caller {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Caller")
            .field("name", &self.name)
            .field("context", &self.context)
            .finish_non_exhaustive()
    }
}

/// A session ready to serve signed-in callers: the views each caller reads, what was left out for each, and the result cache problems its scans meet.
#[derive(Debug)]
pub struct ServeSession {
    /// Each caller's name and the views it reads, by name, in the tokens file's order.
    pub views: Vec<(String, Vec<String>)>,
    /// Each view or column left out for a caller, and why, such as a view whose rls reads a context key its token does not give.
    pub omitted: Vec<String>,
    /// Each problem the result cache meets while answering; the answer is still given, so these are only reported.
    pub(crate) problems: UnboundedReceiver<CacheError>,
    /// The callers and catalogs of the project as it was read.
    pub(crate) generation: Generation,
}

/// What clients sign in to for one reading of the project: each caller with the catalog it reads, and the catalogs of callers signed in by access token, built per context when first asked for. A client keeps the generation it signed in to.
#[derive(Debug)]
pub(crate) struct Generation {
    pub(crate) callers: Vec<SignedInCaller>,
    pub(crate) catalogs: Arc<ContextCatalogs>,
}

/// Where a connected server reads the project: the route of a SQLBuild server returning the semantic document a target's current snapshot published, and the service-account key it signs in with. Its `Debug` leaves the key out.
#[derive(Clone)]
pub struct SemanticSource {
    /// The route, such as `https://sqb.example.com/api/control/locations/{location}/targets/prod/snapshot-documents/semantic`.
    pub url: String,
    /// The service-account key, sent as a bearer token.
    pub key: String,
}

impl std::fmt::Debug for SemanticSource {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SemanticSource")
            .field("url", &self.url)
            .finish_non_exhaustive()
    }
}

/// The project as a SQLBuild server last returned it: the ETag it named it by, which a later read sends back, and the project.
#[derive(Debug)]
pub struct FetchedProject {
    pub etag: String,
    pub loaded: sqlmetric::project::models::LoadedProject,
}

/// How a connected server follows its project: where it reads it and the ETag it holds, how long it waits between reads, the callers each new reading is signed in for, and how it types a project's columns through a read-only connection to the target (`retype`).
pub struct Following {
    pub source: SemanticSource,
    pub etag: String,
    pub every: std::time::Duration,
    pub callers: Vec<Caller>,
    pub retype: Retype,
}

impl std::fmt::Debug for Following {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Following")
            .field("source", &self.source)
            .field("etag", &self.etag)
            .field("every", &self.every)
            .finish_non_exhaustive()
    }
}

/// A caller as the server signs it in: the SHA-256 of its token, its name and the views it reads. Its `Debug` leaves the hash out.
#[derive(Clone)]
pub(crate) struct SignedInCaller {
    pub(crate) token_sha256: [u8; 32],
    pub(crate) name: String,
    pub(crate) catalog: ViewCatalog,
}

impl std::fmt::Debug for SignedInCaller {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignedInCaller")
            .field("name", &self.name)
            .finish_non_exhaustive()
    }
}

/// Where `sqlmetric serve` answers MCP over HTTP, and with what TLS identity: built by `listening`, which refuses an address other machines reach without TLS.
pub struct Listening {
    pub(crate) http: SocketAddr,
    pub(crate) tls: Option<TlsAcceptor>,
}

impl std::fmt::Debug for Listening {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Listening")
            .field("http", &self.http)
            .field("tls", &self.tls.is_some())
            .finish()
    }
}

/// A TLS certificate chain and its private key, read by `tls_identity`.
pub struct TlsIdentity {
    pub(crate) http: TlsAcceptor,
}

impl std::fmt::Debug for TlsIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TlsIdentity")
    }
}

/// The `[oauth]` table of a tokens file: who issues the access tokens MCP clients sign in with, the URL this server is known by, which every token must name as its audience, where the issuer publishes its signing keys, and which claims name a caller and give its context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OAuth {
    /// The authorization server's issuer identifier, which each token's `iss` must equal.
    pub issuer: String,
    /// This server's resource URL, such as `https://metrics.example.com/mcp`: each token's `aud` must hold it, and the protected resource metadata names it.
    pub resource: String,
    /// Where the issuer publishes its JSON Web Key Set: `https`, or `http` to a loopback address.
    pub jwks_uri: String,
    /// The claim naming the caller, `sub` unless the file names another.
    pub name_claim: String,
    /// Each context key, with the claim its value is read from, in the file's order.
    pub context_claims: Vec<(String, String)>,
}

/// The signing keys last read from the issuer, when they were last fetched, and whether that fetch failed or found no key, so the keys read before are kept.
#[derive(Debug, Default)]
pub(crate) struct KeySet {
    pub(crate) keys: Vec<Jwk>,
    pub(crate) fetched: Option<Instant>,
    pub(crate) unreadable: bool,
}

/// The catalogs of callers signed in by access token, built for each context when a caller with it first signs in and kept for the life of the server: each reads `project`'s views from `warehouse`, typed through a read-only connection to `target` held only while it is built.
#[derive(Debug)]
pub(crate) struct ContextCatalogs {
    pub(crate) project: Arc<SemanticProject>,
    pub(crate) target: PathBuf,
    pub(crate) warehouse: Arc<Warehouse>,
    pub(crate) built: Mutex<Vec<(QueryContext, ViewCatalog)>>,
    pub(crate) building: Mutex<()>,
}

/// A caller signed in to the HTTP surface: the catalog of the views it reads, and the project of the generation it signed in to, which describes them.
#[derive(Debug, Clone)]
pub(crate) struct HttpCaller {
    pub(crate) catalog: ViewCatalog,
    pub(crate) project: Arc<SemanticProject>,
}

/// The cancel flag of one query the warehouse computes on the blocking pool, set when this is dropped: once the server stops waiting for its rows, as when it outlasts its time limit, the warehouse computes no more of them.
#[derive(Debug, Default)]
pub(crate) struct Cancellation(pub(crate) Arc<AtomicBool>);

impl Drop for Cancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
