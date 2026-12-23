//! `LIKE`, `ILIKE` and `like_escape`, as PostgreSQL 17's `MatchText` and `do_like_escape` compute them over UTF-8, where a backslash escapes the pattern's next character.

use crate::constants::{INVALID_ESCAPE_SEQUENCE, MAX_LIKE_WILDCARDS, STATEMENT_TOO_COMPLEX};
use crate::errors::EngineError;

/// What `MatchText` answers: a match, no match here, or no match anywhere later in the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Matched {
    True,
    False,
    Abort,
}

/// The pattern's refusal when it ends with its escape character.
fn trailing_escape() -> EngineError {
    EngineError::new(
        INVALID_ESCAPE_SEQUENCE,
        "LIKE pattern must not end with escape character",
    )
}

/// The bytes of the UTF-8 character `bytes` starts with: as many as its first byte's leading ones, one for ASCII.
fn char_width(bytes: &[u8]) -> usize {
    let leading: usize = bytes.first().map_or(0, |lead| lead.leading_ones() as usize);
    leading.max(1).min(bytes.len())
}

/// Whether `text` matches `pattern`, `%` matching any characters, `_` one, and a backslash taking the next character as itself; refused when the match reaches a trailing backslash, or the pattern holds more wildcards than the engine recurses through.
pub(crate) fn like(text: &str, pattern: &str) -> Result<bool, EngineError> {
    if pattern.bytes().filter(|byte| *byte == b'%').count() > MAX_LIKE_WILDCARDS {
        return Err(EngineError::new(
            STATEMENT_TOO_COMPLEX,
            "stack depth limit exceeded",
        ));
    }
    Ok(match_text(text.as_bytes(), pattern.as_bytes())? == Matched::True)
}

/// `MatchText` over `text` and `pattern`.
fn match_text(text: &[u8], pattern: &[u8]) -> Result<Matched, EngineError> {
    if pattern == b"%" {
        return Ok(Matched::True);
    }
    let (mut t, mut p): (&[u8], &[u8]) = (text, pattern);
    while !t.is_empty() && !p.is_empty() {
        match p[0] {
            b'\\' => {
                p = &p[1..];
                let Some(literal) = p.first() else {
                    return Err(trailing_escape());
                };
                if *literal != t[0] {
                    return Ok(Matched::False);
                }
            }
            b'%' => {
                p = &p[1..];
                while let Some(next) = p.first() {
                    match next {
                        b'%' => p = &p[1..],
                        b'_' => {
                            if t.is_empty() {
                                return Ok(Matched::Abort);
                            }
                            t = &t[char_width(t)..];
                            p = &p[1..];
                        }
                        _ => break,
                    }
                }
                if p.is_empty() {
                    return Ok(Matched::True);
                }
                let first: u8 = match p[0] {
                    b'\\' => *p.get(1).ok_or_else(trailing_escape)?,
                    literal => literal,
                };
                while !t.is_empty() {
                    if t[0] == first {
                        let matched: Matched = match_text(t, p)?;
                        if matched != Matched::False {
                            return Ok(matched);
                        }
                    }
                    t = &t[char_width(t)..];
                }
                return Ok(Matched::Abort);
            }
            b'_' => {
                t = &t[char_width(t)..];
                p = &p[1..];
                continue;
            }
            literal if literal != t[0] => return Ok(Matched::False),
            _ => {}
        }
        t = &t[1..];
        p = &p[1..];
    }
    if !t.is_empty() {
        return Ok(Matched::False);
    }
    while p.first() == Some(&b'%') {
        p = &p[1..];
    }
    Ok(match p.is_empty() {
        true => Matched::True,
        false => Matched::Abort,
    })
}

/// `like_escape(pattern, escape)`: `pattern` rewritten so a backslash escapes in it, as `ESCAPE escape` asked; an empty escape takes each backslash as itself, and an escape of more than one character is refused.
pub(crate) fn like_escape(pattern: &str, escape: &str) -> Result<String, EngineError> {
    let mut escapes = escape.chars();
    let Some(escape) = escapes.next() else {
        return Ok(pattern.replace('\\', "\\\\"));
    };
    if escapes.next().is_some() {
        return Err(EngineError::new(
            INVALID_ESCAPE_SEQUENCE,
            "invalid escape string",
        ));
    }
    if escape == '\\' {
        return Ok(pattern.to_owned());
    }
    let mut rewritten: String = String::with_capacity(pattern.len() * 2);
    let mut after_escape: bool = false;
    for character in pattern.chars() {
        match character {
            _ if character == escape && !after_escape => {
                rewritten.push('\\');
                after_escape = true;
            }
            '\\' => {
                rewritten.push('\\');
                if !after_escape {
                    rewritten.push('\\');
                }
                after_escape = false;
            }
            _ => {
                rewritten.push(character);
                after_escape = false;
            }
        }
    }
    Ok(rewritten)
}
