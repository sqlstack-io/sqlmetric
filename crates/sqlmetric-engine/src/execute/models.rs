//! A statement the engine reads, and one it answers.

use std::sync::Arc;

use crate::bind::models::BoundSelect;
use crate::execute::types::MetricSource;
use crate::values::models::{PgType, SqlType, Value};

/// One statement of a client's SQL, as SQLBabel's PostgreSQL parser reads it, and its text, from its first token to its last.
#[derive(Clone, Debug)]
pub struct Statement {
    pub(crate) tree: sqlbabel_syntax::Expression,
    pub(crate) text: String,
}

impl Statement {
    /// The statement as the client wrote it, without the `;` that ends it.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// A column the engine answers: its name and type, as RowDescription describes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub sql_type: SqlType,
}

/// A statement the engine answers: its columns, the types of its parameters, the index of the first parameter it reads in the order PostgreSQL's parse analysis meets them, and what computes its row.
#[derive(Clone, Debug)]
pub struct Prepared {
    pub columns: Vec<Column>,
    pub parameters: Vec<PgType>,
    pub first_parameter: Option<usize>,
    pub(crate) select: BoundSelect,
}

/// A relation the engine reads whole, such as a table of `pg_catalog`: each column's name and type, none for a type the engine does not compute with, which a query that reads it leaves to the fallback; and its rows, NULL in each such column.
#[derive(Debug, PartialEq)]
pub struct Table {
    pub columns: Vec<(String, Option<SqlType>)>,
    pub rows: Vec<Vec<Value>>,
}

/// A semantic view a query can aggregate: its schema and name, its columns' names and types, which of them hold metrics, and what plans and answers its metric queries. Its rows are never read whole; each aggregate over it is one metric query.
#[derive(Debug)]
pub struct SemanticView {
    pub schema: String,
    pub name: String,
    pub columns: Vec<(String, SqlType)>,
    pub metrics: Vec<String>,
    pub source: Arc<dyn MetricSource>,
}

/// One metric query over a view: the metrics it reads, the dimensions it groups by, and its filters as the semantic layer's filter text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricRequest {
    pub view: String,
    pub metrics: Vec<String>,
    pub group_by: Vec<String>,
    pub filters: Vec<String>,
}
