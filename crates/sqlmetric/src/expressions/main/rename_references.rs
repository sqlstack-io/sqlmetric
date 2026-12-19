//! `rename_references`: an SQL expression with some of the names it reads renamed.

use sqlbabel_syntax::{Dialect, Expression, ExpressionWalk, ParseOptions};

use crate::expressions::_helpers::dotted::dotted_parts;
use crate::expressions::errors::ExpressionError;

/// `sql` with each name `from`, in any case, replaced by `to`, for each `(from, to)` in `renames`; a dotted `from` names a whole dotted name.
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
    let names: Vec<(usize, usize, String)> = statements
        .iter()
        .flat_map(|statement| statement.dfs())
        .filter_map(name_at)
        .collect();
    let mut edits: Vec<(usize, usize, &str)> = Vec::new();
    for (start, end, dotted) in &names {
        let inside_another: bool = names.iter().any(|(outer_start, outer_end, _)| {
            outer_start <= start && end <= outer_end && outer_end - outer_start > end - start
        });
        if inside_another {
            continue;
        }
        if let Some((_, to)) = renames
            .iter()
            .find(|(from, _)| from.eq_ignore_ascii_case(dotted))
        {
            edits.push((start.saturating_sub(prefix), end.saturating_sub(prefix), to));
        }
    }
    edits.sort_by_key(|(start, _, _)| *start);
    Ok(edits)
}

/// The character range and dotted text of the name `node` is, if it is a column or a dotted name.
fn name_at(node: &Expression) -> Option<(usize, usize, String)> {
    match node {
        Expression::Column(column) => {
            let span = column.span?;
            let mut parts: Vec<&str> = column
                .table
                .iter()
                .map(|table| table.name.as_str())
                .collect();
            parts.push(&column.name.name);
            Some((span.start, span.end, parts.join(".")))
        }
        Expression::Dot(dot) => {
            let (start, parts) = dotted_parts(node)?;
            Some((start, dot.field.span?.end, parts.join(".")))
        }
        _ => None,
    }
}
