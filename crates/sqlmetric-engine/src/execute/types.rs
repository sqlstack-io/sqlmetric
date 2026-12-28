//! The interface the engine reads relations through.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::errors::EngineError;
use crate::execute::models::{MetricRequest, SemanticView, Table};
use crate::values::models::{SqlType, Value};

/// The rows of one metric query, read as the warehouse computes them: its view's rows, one per group of `group_by`'s dimensions, each those dimensions' values then `metrics`' values, in order; an error ends them.
pub type MetricRows<'a> = Box<dyn Iterator<Item = Result<Vec<Value>, EngineError>> + 'a>;

/// Where a query's relations are found: the table a `FROM` clause names, by its schema when it names one, as the session's `search_path` finds it otherwise; none for a relation the engine does not read, so the statement is refused. `view` finds a semantic view the same way, none by default, `function` a catalog function by the schema a call names, none when it names none or `pg_catalog`, and `objects` the catalog's relations, types or schemas by name and oid, as the reg types read and write them, none by default, so a statement reading one is refused.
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

    fn objects(&self, _kind: ObjectKind) -> Option<Arc<dyn CatalogObjects>> {
        None
    }
}

/// The kind of catalog object a reg type names: a function, as `regproc` names it and `regprocedure` names it with its argument types, a relation, as `regclass` does, a type, as `regtype` does, or a schema, as `regnamespace` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    Function,
    Procedure,
    Relation,
    Type,
    Namespace,
}

/// The catalog's objects of one kind, as `Relations::objects` finds them: `oids`, the oids of the objects `name` names, in `schema` when given, else along the session's search path, with `pg_catalog` first, the first schema holding one, none when there is none, more than one only for an overloaded function's name; and `text`, how PostgreSQL's output function writes the object of `oid`, qualified and quoted as it qualifies and quotes it, none when there is none.
pub trait CatalogObjects: std::fmt::Debug + Send + Sync {
    fn oids(&self, schema: Option<&str>, name: &str) -> Vec<u32>;

    fn text(&self, oid: u32) -> Option<String>;
}

/// A function of PostgreSQL's catalog the caller computes, as `Relations::function` finds it for a call's name and argument types: its name, schema-qualified outside `pg_catalog`, which with the types it takes tells two calls of the same function apart from others, the types it takes, which the call's arguments are coerced to, the type it answers, whether a NULL argument makes it answer NULL without being called, and its answer over its arguments' values, or the error PostgreSQL raises for them, as a reg type's input function raises for an object it does not find, where the functions clients call over `pg_catalog` answer NULL. The engine computes it once per row it is read for, as a stable function, never folded.
pub trait CatalogFunction: std::fmt::Debug + Send + Sync {
    fn name(&self) -> String;

    fn takes(&self) -> Vec<SqlType>;

    fn result(&self) -> SqlType;

    fn strict(&self) -> bool;

    fn call(&self, args: &[Value]) -> Result<Value, EngineError>;

    /// Whether `call` can answer an error for some row, so the order rows are read in decides which error is raised; none of the catalog's own functions does by default.
    fn can_fail(&self) -> bool {
        false
    }

    /// How many calls PostgreSQL's planner costs a call at, its `pg_proc.procost`: one for the catalog's own functions.
    fn calls(&self) -> u32 {
        1
    }
}

/// What answers a semantic view's metric queries: whether the semantic layer plans `request`, asked while binding so a request it refuses is refused with its diagnostic, and its rows, computed by the warehouse when the query runs.
pub trait MetricSource: std::fmt::Debug + Send + Sync {
    fn plans(&self, request: &MetricRequest) -> Result<(), String>;

    /// `request`'s rows, read as the warehouse computes them, its query stopped once `cancelled` is set or the rows are dropped.
    fn rows<'a>(
        &'a self,
        request: &MetricRequest,
        cancelled: &'a AtomicBool,
    ) -> Result<MetricRows<'a>, EngineError>;
}
