//! The interface the engine reads relations through.

use std::sync::Arc;

use crate::execute::models::Table;

/// Where a query's relations are found: the table a `FROM` clause names, by its schema when it names one, as the session's `search_path` finds it otherwise; none for a relation the engine does not read, so the statement falls back.
pub trait Relations: std::fmt::Debug {
    fn relation(&self, schema: Option<&str>, name: &str) -> Option<Arc<Table>>;
}
