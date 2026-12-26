//! Arrays read from and written as text, as PostgreSQL 17's `array_in` and `array_out` read and write them, and `int2vector` and `oidvector`, as their input and output functions do.

use crate::constants::{
    ARRAY_MAX_DIMENSIONS, ARRAY_SUBSCRIPT_ERROR, INVALID_TEXT_REPRESENTATION,
    PROGRAM_LIMIT_EXCEEDED,
};
use crate::errors::EngineError;
use crate::values::_helpers::temporal::temporal_text::TextFailure;
use crate::values::models::{ArrayDim, ArrayValue, Value};

/// The white space `array_isspace` skips and quotes: space, tab, newline, carriage return, vertical tab and form feed.
const ARRAY_SPACES: [char; 6] = [' ', '\t', '\n', '\r', '\u{b}', '\u{c}'];

/// The text `array_out` writes for a NULL element, which it quotes when an element's text is it.
const NULL_ELEMENT: &str = "NULL";

/// `array` as `array_out` writes it, each element's text as `element_text` writes it: `{}` for an empty array, each dimension's elements in braces, separated by commas, an element quoted with `"` and `\` escaped when its text is empty, reads as NULL, or holds a brace, quote, backslash, comma or white space, and its dimensions written first, as `[1:2]=`, when one does not start at 1. An `int2vector` or `oidvector` writes its elements separated by spaces.
pub(crate) fn array_text(
    array: &ArrayValue,
    element_text: &dyn Fn(&Value) -> Option<String>,
) -> String {
    let texts: Vec<Option<String>> = array.items.iter().map(element_text).collect();
    if array.vector {
        return texts
            .into_iter()
            .map(Option::unwrap_or_default)
            .collect::<Vec<_>>()
            .join(" ");
    }
    if array.dims.is_empty() {
        return "{}".to_owned();
    }
    let mut written: String = String::new();
    if array.dims.iter().any(|dim| dim.lower != 1) {
        for dim in &array.dims {
            written.push_str(&format!("[{}:{}]", dim.lower, dim.lower + (dim.length - 1)));
        }
        written.push('=');
    }
    let lengths: Vec<usize> = array
        .dims
        .iter()
        .map(|dim| usize::try_from(dim.length).unwrap_or_default())
        .collect();
    written.push_str(&level_text(&lengths, &texts));
    written
}

/// The elements of one level of an array of `lengths`, in braces, `items` holding the level's elements in order.
fn level_text(lengths: &[usize], items: &[Option<String>]) -> String {
    let Some((length, inner)) = lengths.split_first() else {
        return "{}".to_owned();
    };
    let parts: Vec<String> = match inner.is_empty() {
        true => items
            .iter()
            .take(*length)
            .map(|item| {
                item.as_deref()
                    .map_or_else(|| NULL_ELEMENT.to_owned(), quoted_element)
            })
            .collect(),
        false => items
            .chunks(inner.iter().product::<usize>().max(1))
            .take(*length)
            .map(|chunk| level_text(inner, chunk))
            .collect(),
    };
    format!("{{{}}}", parts.join(","))
}

/// An element's `text` as `array_out` writes it, quoted when it must be.
fn quoted_element(text: &str) -> String {
    let quoted: bool = text.is_empty()
        || text.eq_ignore_ascii_case(NULL_ELEMENT)
        || text
            .chars()
            .any(|c| matches!(c, '"' | '\\' | '{' | '}' | ',') || ARRAY_SPACES.contains(&c));
    if !quoted {
        return text.to_owned();
    }
    let mut written: String = String::with_capacity(text.len() + 2);
    written.push('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            written.push('\\');
        }
        written.push(c);
    }
    written.push('"');
    written
}

/// `text` read as an array, as `array_in` reads it, each element read by `read_element`: optional dimensions such as `[0:1]=`, then nested braces holding elements separated by commas, an element quoted with `"` or bare, `\` escaping the next character, white space around a bare element dropped, a bare `NULL` read as NULL, and braces holding no elements at the same depth throughout read as an empty array. Refused with 22P02 when it is no array literal, or when its sub-arrays or stated dimensions do not match its elements, stated dimensions included for an empty array; with 2202E for a stated upper bound below its lower bound; with 54000 for a stated upper bound of 2147483647 and past six dimensions.
pub(crate) fn array_from_text(
    text: &str,
    read_element: &dyn Fn(&str) -> Result<Value, TextFailure>,
) -> Result<ArrayValue, TextFailure> {
    let malformed = || {
        Some(EngineError::new(
            INVALID_TEXT_REPRESENTATION,
            format!("malformed array literal: \"{text}\""),
        ))
    };
    let chars: Vec<char> = text.chars().collect();
    let mut at: usize = skip_spaces(&chars, 0);
    let stated: Option<Vec<ArrayDim>> = match chars.get(at) {
        Some('[') => {
            let (bounds, after) = stated_dims(&chars, at).ok_or_else(malformed)?;
            at = skip_spaces(&chars, after);
            let mut dims: Vec<ArrayDim> = Vec::new();
            for (lower, upper) in bounds {
                if upper == i32::MAX {
                    return Err(Some(EngineError::new(
                        PROGRAM_LIMIT_EXCEEDED,
                        format!("array upper bound is too large: {upper}"),
                    )));
                }
                let length: i32 = match upper.checked_sub(lower) {
                    Some(span) if span >= 0 => span.checked_add(1).ok_or_else(malformed)?,
                    _ => {
                        return Err(Some(EngineError::new(
                            ARRAY_SUBSCRIPT_ERROR,
                            "upper bound cannot be less than lower bound",
                        )));
                    }
                };
                dims.push(ArrayDim { lower, length });
            }
            Some(dims)
        }
        _ => None,
    };
    if chars.get(at) != Some(&'{') {
        return Err(malformed());
    }
    let (after, shape): (usize, Shape) =
        read_level(&chars, at, 0, Shape::default()).ok_or_else(malformed)?;
    if skip_spaces(&chars, after) != chars.len() {
        return Err(malformed());
    }
    if shape.lengths.len() > ARRAY_MAX_DIMENSIONS {
        return Err(Some(EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!(
                "number of array dimensions ({}) exceeds the maximum allowed ({ARRAY_MAX_DIMENSIONS})",
                shape.lengths.len()
            ),
        )));
    }
    let items: Vec<Value> = shape
        .items
        .iter()
        .map(|item| match item {
            None => Ok(Value::Null),
            Some(text) => read_element(text),
        })
        .collect::<Result<_, _>>()?;
    let dims: Vec<ArrayDim> = match (stated, items.is_empty()) {
        (Some(_), true) => return Err(malformed()),
        (None, true) => Vec::new(),
        (Some(stated), false) => {
            let matching: bool = stated.len() == shape.lengths.len()
                && stated.iter().zip(&shape.lengths).all(|(dim, length)| {
                    Some(usize::try_from(dim.length).unwrap_or(usize::MAX)) == *length
                });
            if !matching {
                return Err(malformed());
            }
            stated
        }
        (None, false) => shape
            .lengths
            .iter()
            .map(|length| ArrayDim {
                lower: 1,
                length: length.map_or(i32::MAX, |length| i32::try_from(length).unwrap_or(i32::MAX)),
            })
            .collect(),
    };
    Ok(ArrayValue {
        dims,
        items,
        vector: false,
    })
}

/// What `read_level` has read: each depth's length, settled by its first sub-array, and the elements' texts, NULL for a bare `NULL`.
#[derive(Default)]
struct Shape {
    lengths: Vec<Option<usize>>,
    items: Vec<Option<String>>,
    /// The depth elements are read at, settled by the first element.
    leaf_depth: Option<usize>,
}

/// One level of braces at `at`, of `depth`, read into `shape`; the position after its closing brace and `shape` with the level read, none when it is malformed.
fn read_level(chars: &[char], at: usize, depth: usize, mut shape: Shape) -> Option<(usize, Shape)> {
    let mut at: usize = skip_spaces(chars, at + 1);
    let mut count: usize = 0;
    if chars.get(at) == Some(&'}') && *shape.leaf_depth.get_or_insert(depth) != depth {
        return None;
    }
    while chars.get(at) != Some(&'}') {
        match chars.get(at)? {
            '{' => {
                if shape.leaf_depth.is_some_and(|leaf| leaf <= depth) {
                    return None;
                }
                (at, shape) = read_level(chars, at, depth + 1, shape)?;
            }
            _ => {
                if *shape.leaf_depth.get_or_insert(depth) != depth {
                    return None;
                }
                let (item, after) = read_element(chars, at)?;
                shape.items.push(item);
                at = after;
            }
        }
        count += 1;
        at = skip_spaces(chars, at);
        match chars.get(at)? {
            ',' => at = skip_spaces(chars, at + 1),
            '}' => {}
            _ => return None,
        }
    }
    if shape.lengths.len() <= depth {
        shape.lengths.resize(depth + 1, None);
    }
    match &mut shape.lengths[depth] {
        Some(length) if *length != count => return None,
        Some(_) => {}
        unset => *unset = Some(count),
    }
    Some((at + 1, shape))
}

/// The element at `at`: a quoted one's text, a bare one's without the white space around it, NULL for a bare `NULL`; and the position after it. None when it is malformed.
fn read_element(chars: &[char], at: usize) -> Option<(Option<String>, usize)> {
    let mut text: String = String::new();
    let mut at: usize = at;
    if chars[at] == '"' {
        at += 1;
        loop {
            match chars.get(at)? {
                '\\' => {
                    text.push(*chars.get(at + 1)?);
                    at += 2;
                }
                '"' => return Some((Some(text), at + 1)),
                c => {
                    text.push(*c);
                    at += 1;
                }
            }
        }
    }
    let mut kept: usize = 0;
    let mut escaped: bool = false;
    loop {
        match chars.get(at)? {
            ',' | '}' => break,
            '{' | '"' => return None,
            '\\' => {
                text.push(*chars.get(at + 1)?);
                kept = text.len();
                escaped = true;
                at += 2;
            }
            c => {
                text.push(*c);
                if !ARRAY_SPACES.contains(c) {
                    kept = text.len();
                }
                at += 1;
            }
        }
    }
    text.truncate(kept);
    if text.is_empty() && !escaped {
        return None;
    }
    match !escaped && text.eq_ignore_ascii_case(NULL_ELEMENT) {
        true => Some((None, at)),
        false => Some((Some(text), at)),
    }
}

/// The bounds stated at `at`, as `[1:2][0:3]=` or `[2]=`, each lower and upper, and the position after the `=`; none when they are malformed.
fn stated_dims(chars: &[char], at: usize) -> Option<(Vec<(i32, i32)>, usize)> {
    let mut dims: Vec<(i32, i32)> = Vec::new();
    let mut at: usize = at;
    while chars.get(at) == Some(&'[') {
        let close: usize = at + chars[at..].iter().position(|c| *c == ']')?;
        let inside: String = chars[at + 1..close].iter().collect();
        let bound = |text: &str| text.trim().parse::<i32>();
        let (Ok(lower), Ok(upper)) = (match inside.split_once(':') {
            Some((lower, upper)) => (bound(lower), bound(upper)),
            None => (Ok(1), bound(&inside)),
        }) else {
            return None;
        };
        dims.push((lower, upper));
        at = skip_spaces(chars, close + 1);
    }
    match chars.get(at) {
        Some('=') => Some((dims, at + 1)),
        _ => None,
    }
}

/// The position of the first character at or after `at` that is no white space.
fn skip_spaces(chars: &[char], at: usize) -> usize {
    chars[at.min(chars.len())..]
        .iter()
        .position(|c| !ARRAY_SPACES.contains(c))
        .map_or(chars.len(), |skipped| at + skipped)
}

/// `text` read as an `int2vector` or `oidvector`, as their input functions read it: elements separated by white space, each read by `read_element`, in one dimension indexed from 0, which an empty vector keeps.
pub(crate) fn vector_from_text(
    text: &str,
    read_element: &dyn Fn(&str) -> Result<Value, TextFailure>,
) -> Result<ArrayValue, TextFailure> {
    let items: Vec<Value> = text
        .split(|c: char| ARRAY_SPACES.contains(&c))
        .filter(|item| !item.is_empty())
        .map(read_element)
        .collect::<Result<_, _>>()?;
    Ok(ArrayValue {
        dims: vec![ArrayDim {
            lower: 0,
            length: i32::try_from(items.len()).unwrap_or(i32::MAX),
        }],
        items,
        vector: true,
    })
}
