//! `rename_references`: an SQL expression with some of the bare names it reads renamed.

use sqlbabel_syntax::{Dialect, Expression, ExpressionWalk, ParseOptions};

use crate::expressions::errors::ExpressionError;

/// `sql` with each unqualified name `from`, in any case, replaced by `to`, for each `(from, to)` in `renames`.
pub fn rename_references(
    sql: &str,
    renames: &[(String, String)],
) -> Result<String, ExpressionError> {
    if renames.is_empty() {
        return Ok(sql.to_owned());
    }
    let edits: Vec<(usize, usize, &str)> = rename_edits(sql, renames)?;
    let characters: Vec<char> = sql.chars().collect();
    let mut renamed: String = String::new();
    let mut next: usize = 0;
    for (start, end, to) in edits {
        renamed.extend(characters.iter().take(start).skip(next));
        renamed.push_str(to);
        next = end;
    }
    renamed.extend(characters.iter().skip(next));
    Ok(renamed)
}

/// The character range of each name in `sql` that `renames` renames, in order, with its new name.
fn rename_edits<'renames>(
    sql: &str,
    renames: &'renames [(String, String)],
) -> Result<Vec<(usize, usize, &'renames str)>, ExpressionError> {
    let prefix: usize = "SELECT ".chars().count();
    let statements = sqlbabel_parse::parse_statements(
        &format!("SELECT {sql}"),
        Dialect::DuckDB,
        &ParseOptions::default(),
    )
    .map_err(|error| ExpressionError {
        message: error.to_string(),
    })?;
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for node in statements.iter().flat_map(|statement| statement.dfs()) {
        let Expression::Column(column) = node else {
            continue;
        };
        let renamed = renames
            .iter()
            .find(|(from, _)| from.eq_ignore_ascii_case(&column.name.name));
        if let (None, Some((_, to)), Some(span)) = (&column.table, renamed, column.span) {
            edits.push((
                span.start.saturating_sub(prefix),
                span.end.saturating_sub(prefix),
                to,
            ));
        }
    }
    edits.sort_by_key(|(start, _, _)| *start);
    Ok(edits)
}
