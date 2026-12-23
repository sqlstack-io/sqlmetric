//! `parse_statements`: the statements of a client's SQL, as PostgreSQL 18's grammar reads them.

use crate::execute::models::Statement;

/// Each statement of `sql`, or none when SQLBabel's PostgreSQL parser refuses it or leaves part of it unread.
pub fn parse_statements(sql: &str) -> Option<Vec<Statement>> {
    let Ok(parsed) = sqlbabel_syntax_postgres::parse(sql) else {
        return None;
    };
    match parsed.gaps.is_empty() {
        true => Some(parsed.statements.into_iter().map(Statement).collect()),
        false => None,
    }
}
