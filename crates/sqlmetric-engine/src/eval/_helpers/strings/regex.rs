//! Regular-expression matches and SIMILAR TO patterns, read by SQLBabel as PostgreSQL 17 reads them and matched with the regex crate.

use std::cell::RefCell;
use std::collections::HashMap;

use regex::Regex;
use sqlbabel_convert::patterns::main::are_match_pattern::are_match_pattern;
use sqlbabel_convert::patterns::main::similar_to_are::similar_to_are;
use sqlbabel_convert::patterns::models::Unread;

use crate::constants::{FEATURE_NOT_SUPPORTED, INVALID_REGULAR_EXPRESSION, MAX_CACHED_PATTERNS};
use crate::errors::EngineError;

thread_local! {
    /// The patterns this thread has compiled, by PostgreSQL pattern and whether it folds case, so a pattern a column repeats compiles once.
    static COMPILED: RefCell<HashMap<(String, bool), Regex>> = RefCell::new(HashMap::new());
}

/// Whether `text` matches the advanced regular expression `pattern`, folding ASCII letters when `insensitive`, as PostgreSQL's `~` and `~*` answer in the C locale. A pattern PostgreSQL refuses raises its 2201B error; one no rule reads alike is refused with 0A000.
pub(crate) fn regex_match(
    text: &str,
    pattern: &str,
    insensitive: bool,
) -> Result<bool, EngineError> {
    let key: (String, bool) = (pattern.to_owned(), insensitive);
    let cached: Option<bool> = COMPILED.with(|compiled| {
        compiled
            .borrow()
            .get(&key)
            .map(|regex| regex.is_match(text))
    });
    if let Some(matched) = cached {
        return Ok(matched);
    }
    let written: String = are_match_pattern(pattern, insensitive).map_err(unread)?;
    let regex: Regex = Regex::new(&written).map_err(|_| {
        unread(Unread::Unsupported(
            "a pattern the regex crate cannot compile",
        ))
    })?;
    let matched: bool = regex.is_match(text);
    COMPILED.with(|compiled| {
        let mut compiled = compiled.borrow_mut();
        if compiled.len() >= MAX_CACHED_PATTERNS {
            compiled.clear();
        }
        compiled.insert(key, regex);
    });
    Ok(matched)
}

/// The advanced regular expression PostgreSQL's `similar_to_escape` writes for the SIMILAR TO `pattern`, escaped by `escape`: a backslash when `None`.
pub(crate) fn similar_escape(pattern: &str, escape: Option<&str>) -> Result<String, EngineError> {
    similar_to_are(pattern, escape).map_err(unread)
}

/// The error for a pattern SQLBabel does not read: PostgreSQL's own when it refuses the pattern, else 0A000 naming the construct.
fn unread(unread: Unread) -> EngineError {
    match unread {
        Unread::Invalid(message) => EngineError::new(
            INVALID_REGULAR_EXPRESSION,
            format!("invalid regular expression: {message}"),
        ),
        Unread::Unsupported(construct) => EngineError::new(
            FEATURE_NOT_SUPPORTED,
            format!("sqlmetric dev cannot match a regular expression with {construct}"),
        ),
        Unread::Escape(code, message) => EngineError::new(code, message),
    }
}
