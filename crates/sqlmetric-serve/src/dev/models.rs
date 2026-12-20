//! The local server's session and errors.

use std::sync::Arc;

use datafusion::prelude::SessionContext;

/// A session ready to serve: the DataFusion context listing the views, and what it left out.
pub struct DevSession {
    /// The context clients query, with `pg_catalog`, `information_schema` and one table per view.
    pub context: Arc<SessionContext>,
    /// The views listed, by name.
    pub views: Vec<String>,
    /// Each view or column left out, and why, such as a view whose rls reads a context key not given.
    pub omitted: Vec<String>,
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
