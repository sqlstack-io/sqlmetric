//! `format(format, args...)`, ported from PostgreSQL 17's `text_format` in varlena.c: `%s` writes an argument as its type's output function writes it, `%I` quoted as an identifier, `%L` as a literal, each at an argument position (`%2$s`) or the next, padded to a width (`%10s`, `%-10s`, `%*s`, `%*2$s`); `%%` writes `%`.

use sqlbabel_syntax_postgres::keywords::main::keyword::keyword;
use sqlbabel_syntax_postgres::keywords::models::KeywordCategory;

use crate::constants::{
    INVALID_PARAMETER_VALUE, NULL_VALUE_NOT_ALLOWED, NUMERIC_VALUE_OUT_OF_RANGE,
};
use crate::errors::EngineError;
use crate::eval::_helpers::strings::text::quote_literal;
use crate::values::main::value_from_text::value_from_text;
use crate::values::main::value_text::value_text;
use crate::values::models::{PgType, Session, Value};

/// One conversion's parts before its type: the argument position it names, from 1, the width's (`Some(0)` for the next argument's), whether it aligns left, and its width.
#[derive(Default)]
struct Specifier {
    position: Option<usize>,
    width_position: Option<usize>,
    left: bool,
    width: i64,
}

/// PostgreSQL's error for a specifier that ends the format.
fn unterminated() -> EngineError {
    EngineError::new(
        INVALID_PARAMETER_VALUE,
        "unterminated format() type specifier",
    )
}

/// PostgreSQL's error for a position past the last argument.
fn too_few() -> EngineError {
    EngineError::new(INVALID_PARAMETER_VALUE, "too few arguments for format()")
}

/// PostgreSQL's error for a number past `int`'s range.
fn out_of_range() -> EngineError {
    EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "number is out of range")
}

/// PostgreSQL's error for an argument position of 0.
fn position_zero() -> EngineError {
    EngineError::new(
        INVALID_PARAMETER_VALUE,
        "format specifies argument 0, but arguments are numbered from 1",
    )
}

/// The character at `at`, or the error for a format that ends there.
fn at(chars: &[char], at: usize) -> Result<char, EngineError> {
    chars.get(at).copied().ok_or_else(unterminated)
}

/// The decimal digits at `cursor`, none when there are none, and the cursor past them: refused when they reach the format's end or exceed `int`.
fn digits(chars: &[char], mut cursor: usize) -> Result<(Option<i64>, usize), EngineError> {
    let mut number: Option<i64> = None;
    while let Some(digit) = at(chars, cursor)?.to_digit(10) {
        let next: i64 = number.unwrap_or(0) * 10 + i64::from(digit);
        if next > i64::from(i32::MAX) {
            return Err(out_of_range());
        }
        number = Some(next);
        cursor += 1;
    }
    Ok((number, cursor))
}

/// A position read as a number, refused when it is 0.
fn position(number: i64) -> Result<usize, EngineError> {
    match usize::try_from(number) {
        Ok(0) | Err(_) => Err(position_zero()),
        Ok(position) => Ok(position),
    }
}

/// The specifier's parts from `cursor`, just after its `%`, and the cursor at its type, as `text_format_parse_format` reads them.
fn specifier(chars: &[char], cursor: usize) -> Result<(Specifier, usize), EngineError> {
    let mut parts: Specifier = Specifier::default();
    let (number, mut cursor) = digits(chars, cursor)?;
    if let Some(number) = number {
        if at(chars, cursor)? != '$' {
            parts.width = number;
            return Ok((parts, cursor));
        }
        parts.position = Some(position(number)?);
        cursor += 1;
    }
    while at(chars, cursor)? == '-' {
        parts.left = true;
        cursor += 1;
    }
    if at(chars, cursor)? == '*' {
        let (number, after) = digits(chars, cursor + 1)?;
        cursor = after;
        parts.width_position = Some(match number {
            None => 0,
            Some(number) => {
                if at(chars, cursor)? != '$' {
                    return Err(EngineError::new(
                        INVALID_PARAMETER_VALUE,
                        "width argument position must be ended by \"$\"",
                    ));
                }
                cursor += 1;
                position(number)?
            }
        });
    } else {
        let (number, after) = digits(chars, cursor)?;
        cursor = after;
        if let Some(number) = number {
            parts.width = number;
        }
    }
    Ok((parts, cursor))
}

/// The width an argument gives: 0 for NULL, an integer's value, another type's text read as an integer.
fn width_of(value: &Value, session: &Session) -> Result<i64, EngineError> {
    match value {
        Value::Null => Ok(0),
        Value::Int2(width) => Ok(i64::from(*width)),
        Value::Int4(width) => Ok(i64::from(*width)),
        _ => {
            let text: String = value_text(value, session).unwrap_or_default();
            match value_from_text(&text, PgType::Int4, session)? {
                Value::Int4(width) => Ok(i64::from(width)),
                _ => Ok(0),
            }
        }
    }
}

/// `text` padded with spaces to `width` characters, at its right when `left` or the width is negative, as `text_format_append_string` pads it.
fn padded(text: &str, left: bool, width: i64) -> Result<String, EngineError> {
    if width == 0 {
        return Ok(text.to_owned());
    }
    if width <= i64::from(i32::MIN) {
        return Err(out_of_range());
    }
    let left: bool = left || width < 0;
    let width: usize = usize::try_from(width.unsigned_abs()).unwrap_or(usize::MAX);
    let fill: String = " ".repeat(width.saturating_sub(text.chars().count()));
    Ok(match left {
        true => format!("{text}{fill}"),
        false => format!("{fill}{text}"),
    })
}

/// `identifier` as PostgreSQL's `quote_identifier` writes it: as it is when it is lower-case letters, digits and underscores, starting with a letter or underscore, and no keyword other than an unreserved one; else in double quotes, each double quote doubled.
fn quote_identifier(identifier: &str) -> String {
    let safe: bool = identifier
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_lowercase() || first == '_')
        && identifier
            .chars()
            .all(|each| each.is_ascii_lowercase() || each.is_ascii_digit() || each == '_')
        && keyword(identifier).is_none_or(|word| word.category == KeywordCategory::Unreserved);
    match safe {
        true => identifier.to_owned(),
        false => format!("\"{}\"", identifier.replace('"', "\"\"")),
    }
}

/// The argument at position `position`, counted from 1, or the error for one past the last.
fn argument(args: &[Value], position: usize) -> Result<&Value, EngineError> {
    position
        .checked_sub(1)
        .and_then(|index| args.get(index))
        .ok_or_else(too_few)
}

/// `format` with each specifier replaced by its argument of `args`, as `text_format` replaces it.
pub(crate) fn format_text(
    format: &str,
    args: &[Value],
    session: &Session,
) -> Result<String, EngineError> {
    let chars: Vec<char> = format.chars().collect();
    let mut written: String = String::with_capacity(format.len());
    let mut next: usize = 1;
    let mut cursor: usize = 0;
    while cursor < chars.len() {
        let character: char = chars[cursor];
        cursor += 1;
        if character != '%' {
            written.push(character);
            continue;
        }
        if at(&chars, cursor)? == '%' {
            written.push('%');
            cursor += 1;
            continue;
        }
        let (mut parts, after) = specifier(&chars, cursor)?;
        cursor = after;
        let conversion: char = at(&chars, cursor)?;
        cursor += 1;
        if !matches!(conversion, 's' | 'I' | 'L') {
            return Err(EngineError::new(
                INVALID_PARAMETER_VALUE,
                format!("unrecognized format() type specifier \"{conversion}\""),
            ));
        }
        if let Some(width_position) = parts.width_position {
            if width_position > 0 {
                next = width_position;
            }
            parts.width = width_of(argument(args, next)?, session)?;
            next += 1;
        }
        if let Some(position) = parts.position {
            next = position;
        }
        let value: &Value = argument(args, next)?;
        next += 1;
        let text: String = match (value, conversion) {
            (Value::Null, 's') => String::new(),
            (Value::Null, 'L') => "NULL".to_owned(),
            (Value::Null, _) => {
                return Err(EngineError::new(
                    NULL_VALUE_NOT_ALLOWED,
                    "null values cannot be formatted as an SQL identifier",
                ));
            }
            (_, _) => {
                let shown: String = value_text(value, session).unwrap_or_default();
                match conversion {
                    'I' => quote_identifier(&shown),
                    'L' => quote_literal(&shown),
                    _ => shown,
                }
            }
        };
        written.push_str(&padded(&text, parts.left, parts.width)?);
    }
    Ok(written)
}
