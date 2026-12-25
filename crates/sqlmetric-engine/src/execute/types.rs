//! The interface the engine reads relations through.

use std::sync::Arc;

use crate::errors::EngineError;
use crate::execute::models::{MetricRequest, SemanticView, Table};
use crate::values::models::{SqlType, Value};

/// The rows of one metric query: its view's rows, one per group of `group_by`'s dimensions, each those dimensions' values then `metrics`' values, in order.
pub type MetricRows = Vec<Vec<Value>>;

/// Where a query's relations are found: the table a `FROM` clause names, by its schema when it names one, as the session's `search_path` finds it otherwise; none for a relation the engine does not read, so the statement falls back. `view` finds a semantic view the same way, none by default, and `function` a catalog function by the schema a call names, none when it names none or `pg_catalog`.
pub trait Relations: std::fmt::Debug {
    fn relation(&self, schema: Option<&str>, name: &str) -> Option<Arc<Table>>;

    fn view(&self, _schema: Option<&str>, _name: &str) -> Option<Arc<SemanticView>> {
        None
    }

    fn function(
        &self,
        _schema: Option<&str>,
        _name: &str,
        _args: &[SqlType],
    ) -> Option<Arc<dyn CatalogFunction>> {
        None
    }
}

/// A function of PostgreSQL's catalog the caller computes, as `Relations::function` finds it for a call's name and argument types: its name, schema-qualified outside `pg_catalog`, which with the types it takes tells two calls of the same function apart from others, the types it takes, which the call's arguments are coerced to, the type it answers, whether a NULL argument makes it answer NULL without being called, and its answer over its arguments' values, which never fails, as the catalog functions clients call over `pg_catalog` answer NULL for an object they do not find. The engine computes it once per row it is read for, as a stable function, never folded.
pub trait CatalogFunction: std::fmt::Debug + Send + Sync {
    fn name(&self) -> String;

    fn takes(&self) -> Vec<SqlType>;

    fn result(&self) -> SqlType;

    fn strict(&self) -> bool;

    fn call(&self, args: &[Value]) -> Value;
}

/// What answers a semantic view's metric queries: whether the semantic layer plans `request`, asked while binding so a request it refuses falls back and is refused where it always was, and its rows, computed by the warehouse when the query runs.
pub trait MetricSource: std::fmt::Debug + Send + Sync {
    fn plans(&self, request: &MetricRequest) -> bool;

    fn rows(&self, request: &MetricRequest) -> Result<MetricRows, EngineError>;
}
