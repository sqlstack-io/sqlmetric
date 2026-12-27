//! `parse_statements`: the statements of a client's SQL, as PostgreSQL 18's grammar reads them.

use sqlbabel_syntax_postgres::scan::models::{Token, TokenKind};

use crate::constants::{FEATURE_NOT_SUPPORTED, SYNTAX_ERROR};
use crate::errors::EngineError;
use crate::execute::models::Statement;

/// Each statement of `sql` with its text. A syntax error is refused as PostgreSQL refuses it, with 42601 and its message; SQL SQLBabel's PostgreSQL parser refuses otherwise, or leaves partly unread, with 0A000. A statement runs from the token after a `;` to the token before the next, as PostgreSQL's parser splits them.
pub fn parse_statements(sql: &str) -> Result<Vec<Statement>, EngineError> {
    let parsed = match sqlbabel_syntax_postgres::parse(sql) {
        Ok(parsed) => parsed,
        Err(error) if error.syntax && !error.guard => {
            return Err(EngineError {
                code: SYNTAX_ERROR,
                message: error.message,
            });
        }
        Err(_) => return Err(unread()),
    };
    if !parsed.gaps.is_empty() {
        return Err(unread());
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
        return Err(unread());
    }
    Ok(parsed
        .statements
        .into_iter()
        .zip(texts)
        .map(|(tree, text)| Statement {
            tree,
            text: text.to_owned(),
        })
        .collect())
}

/// The refusal of SQL that SQLBabel's PostgreSQL parser does not read whole.
fn unread() -> EngineError {
    EngineError {
        code: FEATURE_NOT_SUPPORTED,
        message: "sqlmetric dev cannot read this statement yet".to_owned(),
    }
}
