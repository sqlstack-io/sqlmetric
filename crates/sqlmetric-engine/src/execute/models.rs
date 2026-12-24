//! A statement the engine reads, and one it answers.

use crate::bind::models::BoundSelect;
use crate::values::models::{PgType, SqlType, Value};

/// One statement of a client's SQL, as SQLBabel's PostgreSQL parser reads it.
#[derive(Clone, Debug)]
pub struct Statement(pub(crate) sqlbabel_syntax::Expression);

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
