//! The local server's session and errors, and the recorded catalog's relations and array columns.

use std::collections::HashMap;
use std::sync::Arc;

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
    /// The views as the engine reads them, by name.
    pub(crate) engine_views: Arc<HashMap<String, Arc<SemanticView>>>,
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
