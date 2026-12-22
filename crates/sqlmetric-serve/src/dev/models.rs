//! The local server's session and errors, and the bundled catalog's array columns.

use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::prelude::SessionContext;
use tokio::sync::mpsc::UnboundedReceiver;

use crate::cache::errors::CacheError;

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

/// An integer array or vector column of a bundled `pg_catalog` table: its table, its name, the type of its elements, and whether it is a vector, which PostgreSQL subscripts from 0.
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
