//! The servers' sessions, callers and listening addresses, and the recorded catalog's relations and array columns.

use std::collections::HashMap;
use std::fs::File;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use duckdb::arrow::datatypes::Field;
use jsonwebtoken::jwk::Jwk;
use pgwire::tokio::TlsAcceptor;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::{SemanticView, Table};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::types::{Retype, SettingsSlot};

/// A session ready to serve: the views it lists, what it left out, and the result cache problems its scans meet.
#[derive(Debug)]
pub struct DevSession {
    /// The views listed, by name.
    pub views: Vec<String>,
    /// Each view or column left out, and why, such as a view whose rls reads a context key not given.
    pub omitted: Vec<String>,
    /// Each problem the result cache meets while answering, such as a full disk; the answer is still given, so these are only reported.
    pub(crate) problems: UnboundedReceiver<CacheError>,
    /// The views as the engine reads them, and their listings.
    pub(crate) catalog: ViewCatalog,
    /// The project the views are read from, which MCP's tools describe.
    pub(crate) project: Arc<SemanticProject>,
}

/// How `serve_dev` answers: MCP over HTTP at `/mcp`, or with `--postgres` the Postgres wire protocol, appending each statement clients send to the query log when one is given.
#[derive(Debug)]
pub enum DevDoor {
    /// MCP over HTTP.
    Mcp,
    /// The Postgres wire protocol, with the query log.
    Postgres(Option<File>),
}

/// The semantic views one caller reads, as the engine reads them by name, and `pg_class`, `pg_attribute` and `pg_tables` listing them.
#[derive(Debug, Clone)]
pub(crate) struct ViewCatalog {
    pub(crate) views: Arc<HashMap<String, Arc<SemanticView>>>,
    pub(crate) listings: Arc<HashMap<String, Arc<Table>>>,
    /// The caller context the views were built for, which `query_metrics` plans with.
    pub(crate) context: QueryContext,
    /// The warehouse the views read, which `query_metrics` runs its planned SQL on.
    pub(crate) warehouse: Arc<Warehouse>,
    /// The project holding only the views listed here, which `query_metrics` plans with, so a view the caller does not read is no view at all.
    pub(crate) readable: Arc<SemanticProject>,
}

/// How a text-format column's values are rewritten to read as PostgreSQL writes them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextKind {
    /// Kept as pgwire writes it.
    Kept,
    /// A timestamp, time or interval, whose fraction of a second loses its trailing zeros.
    Fraction,
    /// A float8, written shortest.
    Double,
    /// A float4, written shortest.
    Single,
    /// A `regproc`, written as its function's name.
    Function,
    /// An array of float8 or, when false, of float4, each element written as `Double` or `Single` writes it.
    FloatArray(bool),
}

/// A relation of PostgreSQL 17's catalog as `make pg-catalog-data` recorded it: its columns, each named with the type PostgreSQL writes it as, and its rows.
#[derive(Debug, Clone)]
pub(crate) struct RecordedRelation {
    /// Each column's name and PostgreSQL type, such as `oid` or `"char"`.
    pub(crate) columns: Vec<(String, String)>,
    /// The rows, each value as PostgreSQL writes it as text, or NULL.
    pub(crate) rows: Vec<Vec<Option<String>>>,
}

/// The first line of a recorded relation's file: its columns, each a name and a PostgreSQL type.
#[derive(Debug, serde::Deserialize)]
pub(crate) struct RecordedColumns {
    pub(crate) columns: Vec<(String, String)>,
}

/// A recorded index as `pg_get_indexdef` writes it: whether it is unique, its name, its table's schema and name, its access method and its columns, each name already quoted where PostgreSQL would quote it but the schema's.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct IndexColumns {
    pub(crate) unique: bool,
    pub(crate) name: String,
    pub(crate) schema: String,
    pub(crate) table: String,
    pub(crate) method: String,
    pub(crate) columns: Vec<String>,
}

/// What a `SET` or `RESET` does to the connection that sends it: the metadata key it sets, to a value or, when none, cleared, and the setting reported back to the client with its value.
#[derive(Debug, Default)]
pub(crate) struct Assignment {
    pub(crate) kept: Option<(String, Option<String>)>,
    pub(crate) reported: Option<(String, String)>,
}

/// PostgreSQL's refusal of a value for a setting, raised with 22023 by `SET` and as a FATAL error by a startup option: its message, and the detail and hint it gives with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SettingRefusal {
    pub(crate) message: String,
    pub(crate) detail: Option<String>,
    pub(crate) hint: Option<String>,
}

/// The value a `SET` gives a setting: its default, or the text PostgreSQL shows for it.
pub(crate) enum SetValue {
    Default,
    Text(String),
}

/// Where the engine finds the relations a client's query names: the tables of `pg_catalog`, those whose rows the recorded catalog fixes and the `listings` of the views, by `pg_catalog` or, when `unqualified`, by their name alone, as a `search_path` that lists `pg_catalog` first or not at all finds them; and the semantic `views`, by `public` or their name alone; and the connection's `settings`, as `current_setting` reads them.
#[derive(Debug, Clone)]
pub(crate) struct CatalogRelations {
    pub(crate) unqualified: bool,
    pub(crate) views: Arc<HashMap<String, Arc<SemanticView>>>,
    pub(crate) listings: Arc<HashMap<String, Arc<Table>>>,
    pub(crate) settings: SettingsSlot,
}

/// What answers one view's metric queries for the engine: the core plans each with `context` over `project`, and `warehouse` computes it, its columns typed as `view` lists them.
#[derive(Debug)]
pub(crate) struct ViewSource {
    pub(crate) project: Arc<SemanticProject>,
    pub(crate) context: QueryContext,
    pub(crate) warehouse: Arc<Warehouse>,
    pub(crate) view: ViewTable,
    /// The column the metric counting the view's rows returns, which the view does not list.
    pub(crate) row_count: Option<Field>,
    /// `project` with the view also offering that metric, which only a request reading it is planned over, so every other request plans as the view defines it.
    pub(crate) counting: Arc<SemanticProject>,
    /// How the view's rows are read one by one, or why they are not.
    pub(crate) rows: Result<RowSource, String>,
    /// The ranges of metrics' values on the view's rows that `project` offers: each metric, whether its largest value, and the column of the hidden metric computing it.
    pub(crate) ranges: Vec<(String, bool, Field)>,
    /// Each metric with a value on each of the view's rows and the name a filter reads that value by, such as `order__orders.revenue`; none when the view has no single row grain.
    pub(crate) row_filters: Vec<(String, String)>,
}

/// How a view's rows are read one by one: a metric query over `project`, where the view also offers its model's primary entity `entity` and `counted`, a hidden unfiltered metric counting its rows, grouped by the requested dimensions and `entity`, reading `metrics`, those with a value on each row, and `counted`, so every row the view keeps has a group.
#[derive(Debug)]
pub(crate) struct RowSource {
    pub(crate) project: Arc<SemanticProject>,
    pub(crate) entity: String,
    pub(crate) metrics: Vec<String>,
    pub(crate) counted: String,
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

/// Where the server listens for the Postgres wire protocol when `address` is given, and for HTTP when `http` is given, and with what TLS identity for each: built by `listening`, which refuses an address other machines reach without TLS.
pub struct Listening {
    pub(crate) address: Option<SocketAddr>,
    pub(crate) tls: Option<TlsAcceptor>,
    pub(crate) http: Option<(SocketAddr, Option<TlsAcceptor>)>,
}

impl Listening {
    /// Where the Postgres wire listener listens, when there is one.
    pub fn wire_address(&self) -> Option<SocketAddr> {
        self.address
    }
}

impl std::fmt::Debug for Listening {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Listening")
            .field("address", &self.address)
            .field("tls", &self.tls.is_some())
            .field("http", &self.http.as_ref().map(|(address, _)| address))
            .finish()
    }
}

/// A TLS certificate chain and its private key, read by `tls_identity`.
pub struct TlsIdentity {
    pub(crate) postgres: TlsAcceptor,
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

/// The cancel flag of one statement the engine computes on the blocking pool, set when this is dropped: once the server stops waiting for the statement's rows, as when it outlasts its time limit, the engine computes no more of them.
#[derive(Debug, Default)]
pub(crate) struct Cancellation(pub(crate) Arc<AtomicBool>);

impl Drop for Cancellation {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// A statement's rows as the engine computes them on the blocking pool, the next one sent as the client reads: the first, already read to tell an error before any row from the rows; the rest queued in `rows`; `computing`, the engine's task, awaited once they end to report its panic; `_cancellation`, held only to stop the engine once these are dropped; and how each column is written.
#[derive(Debug)]
pub(crate) struct StreamedRows {
    pub(crate) first: Option<Result<Vec<sqlmetric_engine::Value>, sqlmetric_engine::EngineError>>,
    pub(crate) rows: tokio::sync::mpsc::Receiver<
        Result<Vec<sqlmetric_engine::Value>, sqlmetric_engine::EngineError>,
    >,
    pub(crate) computing: Option<tokio::task::JoinHandle<()>>,
    pub(crate) _cancellation: Cancellation,
    pub(crate) columns: Vec<(sqlmetric_engine::SqlType, bool)>,
    pub(crate) session: sqlmetric_engine::Session,
}
