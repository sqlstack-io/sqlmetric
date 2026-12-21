//! `reads_volatile`: whether SQL reads something other than its data.

use sqlbabel_syntax::{Dialect, Expression, ExpressionWalk, ParseOptions};

use crate::expressions::constants::VOLATILE_READERS;

/// Whether `sql` reads the clock, randomness, a sequence or the session anywhere, such as a project's `current_date` filter, so its rows can change while the data does not; SQL that does not parse counts as reading them.
pub fn reads_volatile(sql: &str) -> bool {
    let Ok(statements) =
        sqlbabel_parse::parse_statements(sql, Dialect::DuckDB, &ParseOptions::default())
    else {
        return true;
    };
    statements
        .iter()
        .flat_map(ExpressionWalk::dfs)
        .any(|node| VOLATILE_READERS.contains(&reader_name(node).as_str()))
}

/// A node's name as `VOLATILE_READERS` lists it: a call's function name, or the node's kind.
fn reader_name(node: &Expression) -> String {
    match node {
        Expression::Function(function) => function.name.to_lowercase(),
        other => other.variant_name().to_owned(),
    }
}
