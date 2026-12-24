//! The interface the engine reads relations through.

use std::sync::Arc;

use crate::errors::EngineError;
use crate::execute::models::{MetricRequest, SemanticView, Table};
use crate::values::models::Value;

/// The rows of one metric query: its view's rows, one per group of `group_by`'s dimensions, each those dimensions' values then `metrics`' values, in order.
pub type MetricRows = Vec<Vec<Value>>;

/// Where a query's relations are found: the table a `FROM` clause names, by its schema when it names one, as the session's `search_path` finds it otherwise; none for a relation the engine does not read, so the statement falls back. `view` finds a semantic view the same way, none by default.
pub trait Relations: std::fmt::Debug {
    fn relation(&self, schema: Option<&str>, name: &str) -> Option<Arc<Table>>;

    fn view(&self, _schema: Option<&str>, _name: &str) -> Option<Arc<SemanticView>> {
        None
    }
}

/// What answers a semantic view's metric queries: whether the semantic layer plans `request`, asked while binding so a request it refuses falls back and is refused where it always was, and its rows, computed by the warehouse when the query runs.
pub trait MetricSource: std::fmt::Debug + Send + Sync {
    fn plans(&self, request: &MetricRequest) -> bool;

    fn rows(&self, request: &MetricRequest) -> Result<MetricRows, EngineError>;
}
