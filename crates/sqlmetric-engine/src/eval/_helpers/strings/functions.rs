//! The text operators and functions the engine computes, over their arguments' values.

use crate::bind::models::Op;
use crate::constants::INTERNAL_ERROR;
use crate::errors::EngineError;
use crate::eval::_helpers::strings::format::format_text;
use crate::eval::_helpers::strings::like::{like, like_escape};
use crate::eval::_helpers::strings::regex::{regex_match, similar_escape};
use crate::eval::_helpers::strings::text::{
    ascii, chr, initcap, left, letter_case, pad, position, quote_literal, repeat, right,
    split_part, substring, trim,
};
use crate::values::main::value_text::value_text;
use crate::values::models::{Session, Value};

/// The characters `btrim`, `ltrim` and `rtrim` take without a second argument, and the fill `lpad` and `rpad` pad with.
const SPACE: &str = " ";

/// The error for arguments binding never gives a text function.
fn mistyped() -> EngineError {
    EngineError::new(INTERNAL_ERROR, "unexpected text function arguments")
}

/// Whether `op` answers NULL arguments itself, where every other call answers NULL for any NULL argument: `concat`, `concat_ws`, `format`, `quote_nullable`, `ARRAY[...]`, `ROW(...)`, `array_to_string`, `string_to_array` and the array concatenations.
pub(crate) fn reads_nulls(op: Op) -> bool {
    matches!(
        op,
        Op::Concat
            | Op::ConcatWs
            | Op::Format
            | Op::QuoteNullable
            | Op::MakeArray
            | Op::MakeRow
            | Op::StackArrays
            | Op::ArrayToString
            | Op::StringToArray
            | Op::ArrayCat
            | Op::ArrayAppend
            | Op::ArrayPrepend
    )
}

/// `op` over `args` when it is a text operator or function, none otherwise.
pub(crate) fn string_function(
    op: Op,
    args: &[Value],
    session: &Session,
) -> Option<Result<Value, EngineError>> {
    let text = |index: usize| match args.get(index) {
        Some(Value::Text(text)) => Ok(text.as_str()),
        _ => Err(mistyped()),
    };
    let number = |index: usize| match args.get(index) {
        Some(Value::Int4(value)) => Ok(*value),
        _ => Err(mistyped()),
    };
    let optional = |index: usize| match args.get(index) {
        None => Ok(SPACE),
        Some(_) => text(index),
    };
    let answer = || -> Result<Value, EngineError> {
        Ok(match op {
            Op::TextConcat => Value::Text(text(0)?.to_owned() + text(1)?),
            Op::Concat => Value::Text(written(args, session)?.concat()),
            Op::ConcatWs => match args.first() {
                Some(Value::Null) | None => Value::Null,
                Some(_) => Value::Text(written(&args[1..], session)?.join(text(0)?)),
            },
            Op::Format => match args.first() {
                Some(Value::Null) | None => Value::Null,
                Some(_) => Value::Text(format_text(text(0)?, &args[1..], session)?),
            },
            Op::Length => Value::Int4(i32::try_from(text(0)?.chars().count()).unwrap_or(i32::MAX)),
            Op::OctetLength => Value::Int4(i32::try_from(text(0)?.len()).unwrap_or(i32::MAX)),
            Op::Upper => Value::Text(letter_case(text(0)?, true)),
            Op::Lower => Value::Text(letter_case(text(0)?, false)),
            Op::Initcap => Value::Text(initcap(text(0)?)),
            Op::Substring => {
                let length: Option<i32> = match args.len() {
                    3 => Some(number(2)?),
                    _ => None,
                };
                Value::Text(substring(text(0)?, number(1)?, length)?)
            }
            Op::Position => Value::Int4(position(text(0)?, text(1)?)),
            Op::Replace => match text(1)?.is_empty() {
                true => Value::Text(text(0)?.to_owned()),
                false => Value::Text(text(0)?.replace(text(1)?, text(2)?)),
            },
            Op::Left => Value::Text(left(text(0)?, number(1)?)),
            Op::Right => Value::Text(right(text(0)?, number(1)?)),
            Op::Lpad | Op::Rpad => {
                Value::Text(pad(text(0)?, number(1)?, optional(2)?, op == Op::Lpad)?)
            }
            Op::Btrim | Op::Ltrim | Op::Rtrim => Value::Text(trim(
                text(0)?,
                optional(1)?,
                op != Op::Rtrim,
                op != Op::Ltrim,
            )),
            Op::SplitPart => Value::Text(split_part(text(0)?, text(1)?, number(2)?)?),
            Op::Reverse => Value::Text(text(0)?.chars().rev().collect()),
            Op::Repeat => Value::Text(repeat(text(0)?, number(1)?)?),
            Op::Md5 => Value::Text(format!("{:x}", md5::compute(text(0)?.as_bytes()))),
            Op::Ascii => Value::Int4(ascii(text(0)?)),
            Op::Chr => Value::Text(chr(number(0)?)?),
            Op::ToHex => match args.first() {
                Some(Value::Int4(value)) => Value::Text(format!("{:x}", value.cast_unsigned())),
                Some(Value::Int8(value)) => Value::Text(format!("{:x}", value.cast_unsigned())),
                _ => return Err(mistyped()),
            },
            Op::QuoteLiteral => Value::Text(quote_literal(text(0)?)),
            Op::QuoteNullable => match args.first() {
                Some(Value::Null) => Value::Text("NULL".to_owned()),
                _ => Value::Text(quote_literal(text(0)?)),
            },
            Op::StartsWith => Value::Bool(text(0)?.starts_with(text(1)?)),
            Op::Like => Value::Bool(like(text(0)?, text(1)?)?),
            Op::ILike => Value::Bool(like(
                &letter_case(text(0)?, false),
                &letter_case(text(1)?, false),
            )?),
            Op::LikeEscape => Value::Text(like_escape(text(0)?, text(1)?)?),
            Op::RegexMatch => Value::Bool(regex_match(text(0)?, text(1)?, false)?),
            Op::RegexIMatch => Value::Bool(regex_match(text(0)?, text(1)?, true)?),
            Op::SimilarToEscape => Value::Text(similar_escape(
                text(0)?,
                match args.len() {
                    1 => None,
                    _ => Some(text(1)?),
                },
            )?),
            _ => return Err(mistyped()),
        })
    };
    match op {
        Op::TextConcat
        | Op::Concat
        | Op::ConcatWs
        | Op::Format
        | Op::Length
        | Op::OctetLength
        | Op::Upper
        | Op::Lower
        | Op::Initcap
        | Op::Substring
        | Op::Position
        | Op::Replace
        | Op::Left
        | Op::Right
        | Op::Lpad
        | Op::Rpad
        | Op::Btrim
        | Op::Ltrim
        | Op::Rtrim
        | Op::SplitPart
        | Op::Reverse
        | Op::Repeat
        | Op::Md5
        | Op::Ascii
        | Op::Chr
        | Op::ToHex
        | Op::QuoteLiteral
        | Op::QuoteNullable
        | Op::StartsWith
        | Op::Like
        | Op::ILike
        | Op::LikeEscape
        | Op::RegexMatch
        | Op::RegexIMatch
        | Op::SimilarToEscape => Some(answer()),
        _ => None,
    }
}

/// The text each non-NULL value of `values` writes, as its type's output function writes it, for `concat` and `concat_ws`.
fn written(values: &[Value], session: &Session) -> Result<Vec<String>, EngineError> {
    values
        .iter()
        .filter(|value| **value != Value::Null)
        .map(|value| value_text(value, session).ok_or_else(mistyped))
        .collect()
}
