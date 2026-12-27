//! `read_tokens`: the callers a tokens file names.

use std::path::Path;

use crate::dev::_helpers::postgres::tokens::{redacted, token_caller};
use crate::dev::constants::OAUTH_TABLE;
use crate::dev::constants::TOKENS_TABLE;
use crate::dev::errors::ServeError;
use crate::dev::models::Caller;

/// The callers the TOML file at `path` names, each a table under `[tokens]` keyed by the SHA-256 of its token in hex, with a `name` and an optional `context` table of text, whole numbers and booleans. An `[oauth]` table beside it is read by `read_oauth`, and a file with one may name no caller here. Fails when the file cannot be read, names no caller and has no `[oauth]` table, gives a key that is not a SHA-256, a caller without a name, two callers one name or one hash, or a context value of another type; no reason quotes the file, so neither a hash nor a token pasted in place of one is printed.
pub fn read_tokens(path: &Path) -> Result<Vec<Caller>, ServeError> {
    let invalid = |reason: String| ServeError::Tokens {
        path: path.display().to_string(),
        reason,
    };
    let text: String = std::fs::read_to_string(path).map_err(|error| invalid(error.to_string()))?;
    let file: toml::Table = toml::from_str(&text).map_err(|error| {
        let line: usize = error
            .span()
            .and_then(|span| text.get(..span.start))
            .map_or(0, |before| before.matches('\n').count() + 1);
        invalid(format!("line {line}: {}", redacted(error.message())))
    })?;
    if file
        .keys()
        .any(|key| key != TOKENS_TABLE && key != OAUTH_TABLE)
    {
        return Err(invalid(format!(
            "only the [{TOKENS_TABLE}] and [{OAUTH_TABLE}] tables are read; move every other key under one"
        )));
    }
    let oauth: bool = file.contains_key(OAUTH_TABLE);
    let empty: toml::Table = toml::Table::new();
    let tokens: &toml::Table = match file.get(TOKENS_TABLE) {
        Some(toml::Value::Table(tokens)) => tokens,
        None if oauth => &empty,
        _ => {
            return Err(invalid(format!(
                "it has no [{TOKENS_TABLE}] table naming a caller"
            )));
        }
    };
    let mut callers: Vec<Caller> = Vec::with_capacity(tokens.len());
    for (key, entry) in tokens {
        let caller: Caller = token_caller(key, entry).map_err(invalid)?;
        if let Some(twin) = callers.iter().find(|earlier| {
            earlier.name == caller.name || earlier.token_sha256 == caller.token_sha256
        }) {
            return Err(invalid(format!(
                "callers \"{}\" and \"{}\" share a name or a token",
                twin.name, caller.name
            )));
        }
        callers.push(caller);
    }
    if callers.is_empty() && !oauth {
        return Err(invalid(format!(
            "its [{TOKENS_TABLE}] table names no caller"
        )));
    }
    Ok(callers)
}
