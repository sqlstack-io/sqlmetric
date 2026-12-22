//! Finding `@@CTX:key` placeholders in a condition, outside its strings, quoted names and comments.

use std::ops::Range;

use sqlbabel_syntax::Dialect;
use sqlbabel_syntax::tokens::models::TokenType;
use sqlbabel_tokenize::{LosslessToken, TokenKind};

use crate::context::constants::CONTEXT_NAMESPACE;
use crate::context::errors::ContextError;

/// Each placeholder's byte range in `condition` and the key it reads, in order.
pub(crate) fn placeholders(condition: &str) -> Result<Vec<(Range<usize>, String)>, ContextError> {
    let tokens: Vec<LosslessToken> =
        sqlbabel_parse::tokenize(condition, Dialect::DuckDB).map_err(|error| {
            ContextError::Invalid(format!("\"{condition}\" is not valid SQL: {error}"))
        })?;
    let mut found: Vec<(Range<usize>, String)> = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if token.kind != TokenKind::Significant(TokenType::AtAt) {
            continue;
        }
        let rest: &[LosslessToken] = &tokens[index + 1..(index + 4).min(tokens.len())];
        let adjacent: bool = rest
            .iter()
            .zip(std::iter::once(token).chain(rest.iter()))
            .all(|(next, previous)| next.start == previous.end);
        match rest {
            [namespace, colon, key]
                if adjacent
                    && namespace.text(condition) == CONTEXT_NAMESPACE
                    && colon.kind == TokenKind::Significant(TokenType::Colon)
                    && is_word(key.text(condition)) =>
            {
                found.push((token.start..key.end, key.text(condition).to_owned()));
            }
            [namespace, ..]
                if namespace.start == token.end
                    && namespace.text(condition) == CONTEXT_NAMESPACE =>
            {
                return Err(ContextError::Invalid(format!(
                    "\"{condition}\" has a @@CTX placeholder without a key; write @@CTX:<key>"
                )));
            }
            _ => {}
        }
    }
    Ok(found)
}

/// Whether `text` is a plain name, such as `region` or `offset`: a letter or `_`, then letters, digits and `_`.
pub(crate) fn is_word(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && text
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
}
