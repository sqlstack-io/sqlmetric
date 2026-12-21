//! Statement shapes an expression may not take: clauses around it, or nodes reading other rows.

use sqlbabel_syntax::expressions::queries::models::Select;
use sqlbabel_syntax::{Dialect, Expression, ExpressionWalk, ParseOptions};

use crate::expressions::constants::{ROW_READERS, SESSION_READERS};
use crate::expressions::errors::ExpressionError;

/// `sql` parsed as DuckDB `SELECT <sql>`, or why it is no single expression over its own row.
pub(crate) fn parsed_expression(sql: &str) -> Result<Expression, ExpressionError> {
    let statements: Vec<Expression> = sqlbabel_parse::parse_statements(
        &format!("SELECT {sql}"),
        Dialect::DuckDB,
        &ParseOptions::default(),
    )
    .map_err(|error| ExpressionError {
        message: error.to_string(),
    })?;
    let Ok([statement]) = <[Expression; 1]>::try_from(statements) else {
        return Err(ExpressionError {
            message: "expected one expression".to_owned(),
        });
    };
    match unsupported_shape(&statement) {
        Some(message) => Err(ExpressionError { message }),
        None => Ok(statement),
    }
}

/// The kind of the first node under `statement` that reads other rows or columns by pattern, such as a subquery, a table or `COLUMNS(...)`.
fn row_reader(statement: &Expression) -> Option<&'static str> {
    statement
        .dfs()
        .filter(|node| !std::ptr::eq(*node, statement))
        .map(reader_kind)
        .find(|kind| ROW_READERS.contains(kind))
}

/// A node's kind: a call of DuckDB's `COLUMNS` as the `columns` node it expands to, and a session-reading call as `session`.
fn reader_kind(node: &Expression) -> &'static str {
    match node {
        Expression::Function(function) if function.name.eq_ignore_ascii_case("columns") => {
            "columns"
        }
        Expression::Function(function)
            if SESSION_READERS
                .iter()
                .any(|name| function.name.eq_ignore_ascii_case(name)) =>
        {
            "session"
        }
        other => other.variant_name(),
    }
}

/// Why `statement`, `SELECT <expr>`, holds more than one plain expression over its own row, or `None`.
pub(crate) fn unsupported_shape(statement: &Expression) -> Option<String> {
    if !is_one_bare_expression(statement) {
        return Some(
            "expected one expression, without an alias, FROM, WHERE or other clause".to_owned(),
        );
    }
    row_reader(statement).map(|reader| {
        format!(
            "an expression reads only its own row's columns, and a {reader} node reads beyond them"
        )
    })
}

/// Whether `statement` is `SELECT <expr>` and nothing more: one unaliased item and no clause.
fn is_one_bare_expression(statement: &Expression) -> bool {
    let Expression::Select(select) = statement else {
        return false;
    };
    let bare = Select {
        expressions: select.expressions.clone(),
        span: select.span,
        select_span: select.select_span,
        list_head_span: select.list_head_span,
        item_spans: select.item_spans.clone(),
        ..Select::default()
    };
    matches!(select.expressions.as_slice(), [item] if !matches!(item, Expression::Alias(_)))
        && **select == bare
}
