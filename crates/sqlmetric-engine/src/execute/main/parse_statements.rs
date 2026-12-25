//! `parse_statements`: the statements of a client's SQL, as PostgreSQL 18's grammar reads them.

use sqlbabel_syntax_postgres::scan::models::{Token, TokenKind};

use crate::execute::models::Statement;

/// Each statement of `sql` with its text, or none when SQLBabel's PostgreSQL parser refuses it or leaves part of it unread. A statement runs from the token after a `;` to the token before the next, as PostgreSQL's parser splits them.
pub fn parse_statements(sql: &str) -> Option<Vec<Statement>> {
    let Ok(parsed) = sqlbabel_syntax_postgres::parse(sql) else {
        return None;
    };
    if !parsed.gaps.is_empty() {
        return None;
    }
    let tokens: Vec<Token> = sqlbabel_syntax_postgres::scan::main::scan::scan(sql);
    let texts: Vec<&str> = tokens
        .split(|token: &Token| token.kind == TokenKind::Char(';'))
        .filter_map(
            |written: &[Token]| match (written.first(), written.last()) {
                (Some(first), Some(last)) => sql.get(first.start..last.end),
                _ => None,
            },
        )
        .collect();
    if texts.len() != parsed.statements.len() {
        return None;
    }
    Some(
        parsed
            .statements
            .into_iter()
            .zip(texts)
            .map(|(tree, text)| Statement {
                tree,
                text: text.to_owned(),
            })
            .collect(),
    )
}
