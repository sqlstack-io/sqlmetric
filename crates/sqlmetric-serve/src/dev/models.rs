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
