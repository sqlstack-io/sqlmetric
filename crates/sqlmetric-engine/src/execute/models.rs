//! A statement the engine reads, and one it answers.

use std::collections::HashMap;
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

/// A relation the engine reads whole, such as a table of `pg_catalog`: each column's name and type, none for a type the engine does not compute with, which a query that reads it is refused for; and its rows, NULL in each such column.
#[derive(Debug, PartialEq)]
pub struct Table {
    pub columns: Vec<(String, Option<SqlType>)>,
    pub rows: Vec<Vec<Value>>,
}

impl Table {
    /// The most rows that hold one same non-NULL value in `column`, which bounds the rows an equality of the column with one value keeps; every row when the column holds a value of a type whose `=` finds values equal that differ, such as a float's `0` and `-0`.
    pub(crate) fn most_sharing_one_value(&self, column: usize) -> usize {
        let mut counts: HashMap<String, usize> = HashMap::new();
        for row in &self.rows {
            match row.get(column) {
                Some(Value::Null) => {}
                Some(
                    value @ (Value::Bool(_)
                    | Value::Int2(_)
                    | Value::Int4(_)
                    | Value::Int8(_)
                    | Value::Oid(_)
                    | Value::Char(_)
                    | Value::Text(_)),
                ) => *counts.entry(format!("{value:?}")).or_default() += 1,
                _ => return self.rows.len(),
            }
        }
        counts.into_values().max().unwrap_or(0)
    }
}

/// A semantic view a query can aggregate: its schema and name, its columns' names and types, which of them hold metrics, the metric its `COUNT(*)` reads, and what plans and answers its metric queries. Its rows are never read whole; each aggregate over it is one metric query.
#[derive(Debug)]
pub struct SemanticView {
    pub schema: String,
    pub name: String,
    pub columns: Vec<(String, SqlType)>,
    pub metrics: Vec<String>,
    /// The metrics whose value is a minimum of their rows, which `MIN` reads as `SUM` does.
    pub minimums: Vec<String>,
    /// The metrics whose value is a maximum of their rows, which `MAX` reads as `SUM` does.
    pub maximums: Vec<String>,
    /// The metric the source counts the view's rows with, which no column lists, and the type the source returns it as: `COUNT(*)` reads its `SUM` from the slot one past the view's columns; or why the view answers no `COUNT(*)`.
    pub row_count: Result<(String, SqlType), String>,
    /// For each metric with a value on each of the view's rows, the metric the source computes the range of those values with, `MIN` then `MAX`, and its type, each read from a slot past the row count's in this order; a `MIN` or `MAX` of a metric that is a minimum or maximum itself reads the metric instead.
    pub row_ranges: Vec<RowRange>,
    /// For each metric with a value on each of the view's rows, the name the semantic layer's filter text reads that value by, such as `order__orders.revenue`, so a `WHERE` on the metric keeps the rows whose value it holds for.
    pub row_filters: Vec<(String, String)>,
    pub source: Arc<dyn MetricSource>,
}

/// The metric a source computes `MIN` or `MAX` of a view's metric with, over its values on the view's rows.
#[derive(Clone, Debug)]
pub struct RowRange {
    /// The view's metric, such as `orders.revenue`.
    pub metric: String,
    /// Whether it is the largest value rather than the smallest.
    pub largest: bool,
    /// The metric the source computes it with, which no column lists.
    pub reads: String,
    pub sql_type: SqlType,
}

impl SemanticView {
    /// The slots of a metric query's row over the view: its columns, its row count, then its row ranges.
    pub fn width(&self) -> usize {
        self.columns.len() + 1 + self.row_ranges.len()
    }

    /// The slot of the metric `name` past the view's columns: its row count or one of its row ranges.
    pub fn slot(&self, name: &str) -> Option<usize> {
        match &self.row_count {
            Ok((counted, _)) if counted == name => Some(self.columns.len()),
            _ => self
                .row_ranges
                .iter()
                .position(|range| range.reads == name)
                .map(|position| self.columns.len() + 1 + position),
        }
    }
}

/// One metric query over a view: the metrics it reads, the dimensions it groups by, and its filters as the semantic layer's filter text; or, when `rows`, the view's rows one by one, each with every dimension in `group_by` and every metric in `metrics`, NULL for a metric with no value on a row, at most `limit` of them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MetricRequest {
    pub view: String,
    pub metrics: Vec<String>,
    pub group_by: Vec<String>,
    pub filters: Vec<String>,
    pub rows: bool,
    pub limit: Option<u64>,
}

/// A statement that sets up a client's session rather than reading rows, as `session_statement` reads it from SQLBabel's tree.
#[derive(Clone, Debug)]
pub enum SessionStatement {
    /// `BEGIN` or `START TRANSACTION`, with any modes.
    Begin,
    /// `COMMIT` or `END`, without `AND CHAIN`.
    Commit,
    /// `ROLLBACK` or `ABORT`, without `AND CHAIN`.
    Rollback,
    /// `SAVEPOINT name`, the savepoint's name in lower case unless it was quoted.
    Savepoint { name: String },
    /// `RELEASE [SAVEPOINT] name`, the name as `Savepoint` keeps it.
    Release { name: String },
    /// `ROLLBACK TO [SAVEPOINT] name`, the name as `Savepoint` keeps it.
    RollbackTo { name: String },
    /// `SET [SESSION | LOCAL] name = value, ...` of the setting `name`, in lower case; its value none for `DEFAULT` or `SET TIME ZONE LOCAL`, and `local` for `SET LOCAL`, which lasts until the transaction ends.
    Set {
        name: String,
        value: Option<Vec<SettingWord>>,
        local: bool,
    },
    /// `SET TRANSACTION` or `SET SESSION CHARACTERISTICS`, which a session that only reads keeps nothing of.
    SetTransaction,
    /// `RESET name` of the setting `name`, in lower case.
    Reset { name: String },
    /// `SHOW name` of the setting `name`, in lower case, as PostgreSQL's grammar names it, `SHOW TIME ZONE` as `timezone`.
    Show { name: String },
    /// `DECLARE name CURSOR FOR query`, but for a `BINARY` cursor, whose rows would be sent in binary: the cursor's name, in lower case unless it was quoted, and its query. Its other options, `SCROLL` and `WITH HOLD`, change nothing for a cursor that reads forward only and outlives its transaction.
    Declare { name: String, query: Box<Statement> },
    /// `FETCH` from the cursor `name`: as many rows as `rows` asks for.
    Fetch { name: String, rows: FetchRows },
    /// `CLOSE name`, or every cursor for `CLOSE ALL`, when `name` is none.
    Close { name: Option<String> },
    /// `DEALLOCATE [PREPARE] name`, the prepared statement's name in lower case unless it was quoted, or every prepared statement for `DEALLOCATE ALL`, when `name` is none.
    Deallocate { name: Option<String> },
    /// `DISCARD ALL`, `PLANS`, `SEQUENCES` or `TEMP` (`TEMPORARY`): `target`, its word as PostgreSQL's tag names it, `ALL`, `PLANS`, `SEQUENCES` or `TEMP`.
    Discard { target: String },
}

/// How many rows a `FETCH` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FetchRows {
    /// `FORWARD count`, `count` or `NEXT`: the next `count` rows, of which a negative count reads backward and 0 reads the current row again.
    Forward(i64),
    /// `ALL` or `FORWARD ALL`: every row left.
    All,
    /// `BACKWARD`, `PRIOR`, `FIRST`, `LAST`, `ABSOLUTE` or `RELATIVE`, which move other than forward.
    Moving,
}

/// One item of a `SET`'s value list, as PostgreSQL's grammar reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingWord {
    /// A string, an identifier, in lower case unless it was quoted, or a boolean keyword, as `true`.
    Text(String),
    /// A number, as written, its sign included.
    Number(String),
}

/// The value a hash join keys a row on, one per `HashClass`: equal values of one class give equal keys.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum HashKey {
    Integer(i64),
    Oid(u32),
    Text(String),
    Bool(bool),
    Char(u8),
    Date(i32),
    Timestamp(i64),
}

impl HashKey {
    /// The key of `value`; none for NULL, which no equality holds for, or a value of another type.
    pub(crate) fn of(value: &Value) -> Option<HashKey> {
        match value {
            Value::Int2(value) => Some(HashKey::Integer(i64::from(*value))),
            Value::Int4(value) => Some(HashKey::Integer(i64::from(*value))),
            Value::Int8(value) => Some(HashKey::Integer(*value)),
            Value::Oid(value) => Some(HashKey::Oid(*value)),
            Value::Text(value) => Some(HashKey::Text(value.clone())),
            Value::Bool(value) => Some(HashKey::Bool(*value)),
            Value::Char(value) => Some(HashKey::Char(*value)),
            Value::Date(value) => Some(HashKey::Date(*value)),
            Value::Timestamp(value) | Value::TimestampTz(value) => Some(HashKey::Timestamp(*value)),
            _ => None,
        }
    }
}
