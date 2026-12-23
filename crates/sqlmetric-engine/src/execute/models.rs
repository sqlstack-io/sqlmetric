//! A statement the engine reads, and one it answers.

use crate::bind::models::BoundSelect;
use crate::values::models::{PgType, SqlType};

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
