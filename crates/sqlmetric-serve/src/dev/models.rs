//! The local server's session and errors, and the recorded catalog's relations and array columns.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::datatypes::{DataType, Field};
use datafusion::arrow::record_batch::RecordBatch;
use datafusion::prelude::SessionContext;
use sqlmetric::context::types::QueryContext;
use sqlmetric::ir::models::SemanticProject;
use sqlmetric_engine::{SemanticView, Table};
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;
use crate::dev::_helpers::pushdown::warehouse::Warehouse;
use crate::dev::_helpers::views::view_table::ViewTable;
use crate::dev::types::SettingsSlot;

/// A session ready to serve: the DataFusion context listing the views, what it left out, and the result cache problems its scans meet.
pub struct DevSession {
    /// The context clients query, with `pg_catalog`, `information_schema` and one table per view.
    pub context: Arc<SessionContext>,
    /// The views listed, by name.
    pub views: Vec<String>,
    /// Each view or column left out, and why, such as a view whose rls reads a context key not given.
    pub omitted: Vec<String>,
    /// Each problem the result cache meets while answering, such as a full disk; the answer is still given, so these are only reported.
    pub(crate) problems: UnboundedReceiver<CacheError>,
    /// The views as the engine reads them, by name: each whose columns all have a type the engine computes with.
    pub(crate) engine_views: Arc<HashMap<String, Arc<SemanticView>>>,
    /// Each view listed, by name, with its columns.
    pub(crate) listed: Vec<(String, Vec<Field>)>,
}

impl std::fmt::Debug for DevSession {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DevSession")
            .field("views", &self.views)
            .field("omitted", &self.omitted)
            .finish_non_exhaustive()
    }
}

/// An integer array or vector column of a recorded `pg_catalog` table: its table, its name, the type of its elements, and whether it is a vector, which PostgreSQL subscripts from 0.
#[derive(Debug)]
pub(crate) struct CatalogArrayColumn {
    pub(crate) table: &'static str,
    pub(crate) column: &'static str,
    pub(crate) element: DataType,
    pub(crate) vector: bool,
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

/// How `to_char` writes a name or a marker, as its pattern is written: in capitals, with a capital first letter, or in lower case.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LetterCase {
    Upper,
    Title,
    Lower,
}

/// A part of a date or a timestamp a `to_char` pattern writes, as PostgreSQL's template patterns name them; a year or an ISO year keeps its last few digits, and a meridiem or an era is written with periods when its pattern has them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateField {
    Hour24,
    Hour12,
    Minute,
    Second,
    Millisecond,
    Microsecond,
    Fraction(u32),
    SecondsOfDay,
    Meridiem(LetterCase, bool),
    Era(LetterCase, bool),
    YearWithComma,
    Year(u32),
    IsoYear(u32),
    MonthName(LetterCase),
    MonthAbbreviation(LetterCase),
    Month,
    RomanMonth(LetterCase),
    DayName(LetterCase),
    DayAbbreviation(LetterCase),
    DayOfYear,
    DayOfMonth,
    DayOfWeek,
    IsoDayOfWeek,
    IsoDayOfYear,
    WeekOfYear,
    WeekOfMonth,
    IsoWeek,
    Century,
    JulianDay,
    Quarter,
    Zone(LetterCase),
    Offset,
    OffsetHours,
    OffsetMinutes,
}

/// The fields `make_timestamp` makes a timestamp of.
#[derive(Debug)]
pub(crate) struct TimestampFields {
    pub(crate) year: i64,
    pub(crate) month: i64,
    pub(crate) day: i64,
    pub(crate) hour: i64,
    pub(crate) minute: i64,
    pub(crate) second: f64,
}

/// A relation of PostgreSQL 17's catalog as `make pg-catalog-data` recorded it: its columns, each named with the type PostgreSQL writes it as, and its rows, as one batch typed as `pg_catalog` answers them.
#[derive(Debug, Clone)]
pub(crate) struct RecordedRelation {
    /// Each column's name and PostgreSQL type, such as `oid` or `"char"`.
    pub(crate) columns: Vec<(String, String)>,
    /// The rows, each value as PostgreSQL writes it as text, or NULL.
    pub(crate) rows: Vec<Vec<Option<String>>>,
    /// The rows, typed.
    pub(crate) batch: RecordBatch,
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

/// The value a `SET` gives a setting: its default, the text PostgreSQL shows for it, or a form dev does not read.
pub(crate) enum SetValue {
    Default,
    Text(String),
    Unreadable,
}

/// A `numeric` as PostgreSQL reads it: its digits, as one integer, and how many of them are places after the point, its display scale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Number {
    pub(crate) digits: num_bigint::BigInt,
    pub(crate) scale: u32,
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
