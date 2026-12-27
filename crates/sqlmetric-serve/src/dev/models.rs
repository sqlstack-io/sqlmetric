//! The servers' sessions, callers and listening addresses, and the recorded catalog's relations and array columns.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;

use pgwire::tokio::TlsAcceptor;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::{SemanticView, Table};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::types::SettingsSlot;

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
}

/// The semantic views one caller reads, as the engine reads them by name, and `pg_class`, `pg_attribute` and `pg_tables` listing them.
#[derive(Debug, Clone)]
pub(crate) struct ViewCatalog {
    pub(crate) views: Arc<HashMap<String, Arc<SemanticView>>>,
    pub(crate) listings: Arc<HashMap<String, Arc<Table>>>,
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
    /// Each caller with the catalog it reads.
    pub(crate) callers: Vec<SignedInCaller>,
    /// Each problem the result cache meets while answering; the answer is still given, so these are only reported.
    pub(crate) problems: UnboundedReceiver<CacheError>,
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

/// Where the server listens, and with what TLS identity: built by `listening`, which refuses an address other machines reach without TLS.
pub struct Listening {
    pub(crate) address: SocketAddr,
    pub(crate) tls: Option<TlsAcceptor>,
}

impl std::fmt::Debug for Listening {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Listening")
            .field("address", &self.address)
            .field("tls", &self.tls.is_some())
            .finish()
    }
}

/// A TLS certificate chain and its private key, read by `tls_identity`.
pub struct TlsIdentity(pub(crate) TlsAcceptor);

impl std::fmt::Debug for TlsIdentity {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("TlsIdentity")
    }
}
