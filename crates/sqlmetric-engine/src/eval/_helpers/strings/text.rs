//! The text functions the engine computes, as PostgreSQL 17's `varlena.c` and `oracle_compat.c` compute them in a UTF-8 database whose character type is `C`: letter case changes only ASCII letters, and lengths count characters.

use crate::constants::{
    INVALID_PARAMETER_VALUE, MAX_ALLOC_SIZE, PROGRAM_LIMIT_EXCEEDED, SUBSTRING_ERROR,
    TEXT_HEADER_BYTES, UTF8_MAX_BYTES,
};
use crate::errors::EngineError;

/// The refusal of a result longer than PostgreSQL allocates.
fn too_large() -> EngineError {
    EngineError::new(PROGRAM_LIMIT_EXCEEDED, "requested length too large")
}

/// Whether a value of `bytes` bytes, its header counted, is more than PostgreSQL allocates.
fn past_allocation(bytes: i64) -> bool {
    bytes.saturating_add(TEXT_HEADER_BYTES) > MAX_ALLOC_SIZE
}

/// The first `count` characters of `text`, all of them when it has fewer, none for a count below 1.
fn first_chars(text: &str, count: i64) -> &str {
    let end: usize = match usize::try_from(count) {
        Ok(count) => text
            .char_indices()
            .nth(count)
            .map_or(text.len(), |(at, _)| at),
        Err(_) => 0,
    };
    &text[..end]
}

/// `upper(text)` or `lower(text)`: ASCII letters only, as the `C` character type changes them.
pub(crate) fn letter_case(text: &str, upper: bool) -> String {
    match upper {
        true => text.to_ascii_uppercase(),
        false => text.to_ascii_lowercase(),
    }
}

/// `initcap(text)`: each ASCII letter after an ASCII letter or digit in lower case, each other in capitals; any other byte, a non-ASCII character's included, starts a word.
pub(crate) fn initcap(text: &str) -> String {
    let mut after_alphanumeric: bool = false;
    text.chars()
        .map(|character| {
            let written: char = match after_alphanumeric {
                true => character.to_ascii_lowercase(),
                false => character.to_ascii_uppercase(),
            };
            after_alphanumeric = written.is_ascii_alphanumeric();
            written
        })
        .collect()
}

/// `substring(text, start [, length])`: the characters from `start`, counting from 1, for `length` of them or to the end; a start before 1 still counts its length from there, and a negative length is refused.
pub(crate) fn substring(
    text: &str,
    start: i32,
    length: Option<i32>,
) -> Result<String, EngineError> {
    let first: i64 = i64::from(start.max(1));
    let count: Option<i64> = match length {
        None => None,
        Some(length) if length < 0 => {
            return Err(EngineError::new(
                SUBSTRING_ERROR,
                "negative substring length not allowed",
            ));
        }
        Some(length) => match start.checked_add(length) {
            None => None,
            Some(end) if end < 1 => return Ok(String::new()),
            Some(end) => Some(i64::from(end) - first),
        },
    };
    let skipped: usize = usize::try_from(first - 1).unwrap_or_default();
    let rest: String = text.chars().skip(skipped).collect();
    Ok(match count {
        None => rest,
        Some(count) => first_chars(&rest, count).to_owned(),
    })
}

/// `left(text, n)`: the first `n` characters, or all but the last `-n`.
pub(crate) fn left(text: &str, n: i32) -> String {
    let count: i64 = match n < 0 {
        true => text.chars().count() as i64 + i64::from(n),
        false => i64::from(n),
    };
    first_chars(text, count).to_owned()
}

/// `right(text, n)`: the last `n` characters, or all but the first `-n`.
pub(crate) fn right(text: &str, n: i32) -> String {
    let skipped: i64 = match n < 0 {
        true => i64::from(n).abs(),
        false => text.chars().count() as i64 - i64::from(n),
    };
    text[first_chars(text, skipped).len()..].to_owned()
}

/// `lpad` or `rpad` (`left`) of `text` to `length` characters with `fill` repeated: a longer text cut to `length`, an empty fill padding nothing; refused past what PostgreSQL allocates.
pub(crate) fn pad(text: &str, length: i32, fill: &str, left: bool) -> Result<String, EngineError> {
    let length: i64 = i64::from(length.max(0));
    let kept: &str = first_chars(text, length);
    let kept_chars: i64 = kept.chars().count() as i64;
    let length: i64 = match fill.is_empty() {
        true => kept_chars,
        false => length,
    };
    if past_allocation(length.saturating_mul(UTF8_MAX_BYTES)) {
        return Err(too_large());
    }
    let padding: String = fill
        .chars()
        .cycle()
        .take(usize::try_from(length - kept_chars).unwrap_or_default())
        .collect();
    Ok(match left {
        true => padding + kept,
        false => kept.to_owned() + &padding,
    })
}

/// `repeat(text, count)`: `text` `count` times, none for a negative count; refused past what PostgreSQL allocates.
pub(crate) fn repeat(text: &str, count: i32) -> Result<String, EngineError> {
    let count: i64 = i64::from(count.max(0));
    let bytes: i64 = i64::try_from(text.len())
        .unwrap_or(i64::MAX)
        .saturating_mul(count);
    if past_allocation(bytes) {
        return Err(too_large());
    }
    Ok(text.repeat(usize::try_from(count).unwrap_or_default()))
}

/// `btrim`, `ltrim` (`start`) or `rtrim` (`end`) of `text`: the characters in `characters` taken from its ends.
pub(crate) fn trim(text: &str, characters: &str, start: bool, end: bool) -> String {
    let trimmed = |character: char| characters.contains(character);
    let text: &str = match start {
        true => text.trim_start_matches(trimmed),
        false => text,
    };
    match end {
        true => text.trim_end_matches(trimmed),
        false => text,
    }
    .to_owned()
}

/// `split_part(text, delimiter, field)`: the field-th piece between delimiters, counting from the end for a negative field, empty past the last; a zero field is refused.
pub(crate) fn split_part(text: &str, delimiter: &str, field: i32) -> Result<String, EngineError> {
    if field == 0 {
        return Err(EngineError::new(
            INVALID_PARAMETER_VALUE,
            "field position must not be zero",
        ));
    }
    if text.is_empty() {
        return Ok(String::new());
    }
    let pieces: Vec<&str> = match delimiter.is_empty() {
        true => vec![text],
        false => text.split(delimiter).collect(),
    };
    let index: i64 = match field > 0 {
        true => i64::from(field) - 1,
        false => pieces.len() as i64 + i64::from(field),
    };
    Ok(match usize::try_from(index) {
        Ok(index) => pieces
            .get(index)
            .map_or_else(String::new, |piece| (*piece).to_owned()),
        Err(_) => String::new(),
    })
}

/// `strpos(text, sought)` and `position(sought IN text)`: where `sought` first starts in `text`, counting characters from 1; 0 when it does not, 1 for an empty `sought`.
pub(crate) fn position(text: &str, sought: &str) -> i32 {
    text.find(sought).map_or(0, |at| {
        i32::try_from(text[..at].chars().count() + 1).unwrap_or(i32::MAX)
    })
}

/// `ascii(text)`: the code of its first character, 0 for an empty text.
pub(crate) fn ascii(text: &str) -> i32 {
    text.chars().next().map_or(0, |character| {
        i32::try_from(u32::from(character)).unwrap_or_default()
    })
}

/// `chr(code)`: the character `code` names; refused for a code below 1, past Unicode, or a surrogate.
pub(crate) fn chr(code: i32) -> Result<String, EngineError> {
    if code < 0 {
        return Err(EngineError::new(
            INVALID_PARAMETER_VALUE,
            "character number must be positive",
        ));
    }
    if code == 0 {
        return Err(EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            "null character not permitted",
        ));
    }
    let code: u32 = code.unsigned_abs();
    if code > u32::from(char::MAX) {
        return Err(EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!("requested character too large for encoding: {code}"),
        ));
    }
    char::from_u32(code).map(String::from).ok_or_else(|| {
        EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!("requested character not valid for encoding: {code}"),
        )
    })
}

/// `quote_literal(text)`: `text` in single quotes, each quote and backslash doubled, with an `E` before when it holds a backslash.
pub(crate) fn quote_literal(text: &str) -> String {
    let doubled: String = text.replace('\'', "''").replace('\\', "\\\\");
    match text.contains('\\') {
        true => format!("E'{doubled}'"),
        false => format!("'{doubled}'"),
    }
}
