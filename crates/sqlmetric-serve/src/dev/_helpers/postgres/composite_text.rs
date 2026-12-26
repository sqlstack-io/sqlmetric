//! `composite_text`: an array or a row value written in text as PostgreSQL 17's `array_out` and `record_out` write it, where pgwire writes a float inside one as Rust does (`1.0`, `1e20`, `inf`, `0` for -0), quotes a nested array in a row, and writes a NULL field as `""`. Each float is written as `float8out` or `float4out` writes it for the session's `extra_float_digits`; integers, text and booleans as PostgreSQL writes them. A value holding any other type is left as pgwire writes it.

use datafusion::arrow::array::{Array, ArrayRef, AsArray};
use datafusion::arrow::datatypes::{
    DataType, Float32Type, Float64Type, Int8Type, Int16Type, Int32Type, Int64Type,
};

use sqlmetric_engine::{Session, Value, value_text};

/// The spaces that make PostgreSQL quote an array element or a record field: ASCII's alone, as `array_isspace` and `record_out` read them.
const ASCII_SPACES: &[char] = &[' ', '\t', '\n', '\r', '\x0b', '\x0c'];

/// The characters that make PostgreSQL quote an array element.
const ARRAY_QUOTED: &[char] = &['{', '}', ',', '"', '\\'];

/// The characters that make PostgreSQL quote a record field.
const RECORD_QUOTED: &[char] = &['(', ')', ',', '"', '\\'];

/// Whether `data_type` is an array or a row `composite_text` writes, every value it holds being of a type it writes.
pub(crate) fn writes_composite(data_type: &DataType) -> bool {
    match data_type {
        DataType::List(element) | DataType::LargeList(element) => {
            writes_element(element.data_type())
        }
        DataType::Struct(fields) => fields.iter().all(|field| writes_element(field.data_type())),
        _ => false,
    }
}

/// Whether a value of `data_type`, inside an array or a row, is written by `composite_text`.
fn writes_element(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Float32
            | DataType::Float64
            | DataType::Int8
            | DataType::Int16
            | DataType::Int32
            | DataType::Int64
            | DataType::Utf8
            | DataType::LargeUtf8
            | DataType::Utf8View
            | DataType::Boolean
    ) || writes_composite(data_type)
}

/// The text of `column`'s value at `row`, an array or a row, as PostgreSQL writes it, its floats for an `extra_float_digits` of `digits`; none when it is NULL or holds a type `writes_composite` does not take.
pub(crate) fn composite_text(column: &ArrayRef, row: usize, digits: i8) -> Option<String> {
    if column.is_null(row) || !writes_composite(column.data_type()) {
        return None;
    }
    let session: Session = Session {
        extra_float_digits: digits,
        time_zone: None,
        iso_styles: true,
        now: 0,
        statement_now: 0,
    };
    value_written(column, row, &session)
}

/// The text of the non-NULL value of `column` at `row`, as PostgreSQL writes it on its own.
fn value_written(column: &ArrayRef, row: usize, session: &Session) -> Option<String> {
    let float = |value: Value| value_text(&value, session);
    match column.data_type() {
        DataType::Float64 => float(Value::Float8(
            column.as_primitive::<Float64Type>().value(row),
        )),
        DataType::Float32 => float(Value::Float4(
            column.as_primitive::<Float32Type>().value(row),
        )),
        DataType::Int8 => Some(column.as_primitive::<Int8Type>().value(row).to_string()),
        DataType::Int16 => Some(column.as_primitive::<Int16Type>().value(row).to_string()),
        DataType::Int32 => Some(column.as_primitive::<Int32Type>().value(row).to_string()),
        DataType::Int64 => Some(column.as_primitive::<Int64Type>().value(row).to_string()),
        DataType::Utf8 => Some(column.as_string::<i32>().value(row).to_owned()),
        DataType::LargeUtf8 => Some(column.as_string::<i64>().value(row).to_owned()),
        DataType::Utf8View => Some(column.as_string_view().value(row).to_owned()),
        DataType::Boolean => Some(
            match column.as_boolean().value(row) {
                true => "t",
                false => "f",
            }
            .to_owned(),
        ),
        DataType::List(_) => array_written(&column.as_list::<i32>().value(row), session),
        DataType::LargeList(_) => array_written(&column.as_list::<i64>().value(row), session),
        DataType::Struct(_) => record_written(column.as_struct().columns(), row, session),
        _ => None,
    }
}

/// `elements` written as `array_out` writes an array: `{a,b}`, a NULL element as `NULL`, a nested array as it is written, any other element quoted when it is empty, reads as `NULL`, or holds a brace, comma, quote, backslash or space.
fn array_written(elements: &ArrayRef, session: &Session) -> Option<String> {
    let nested: bool = matches!(
        elements.data_type(),
        DataType::List(_) | DataType::LargeList(_)
    );
    let mut written: Vec<String> = Vec::with_capacity(elements.len());
    for index in 0..elements.len() {
        if elements.is_null(index) {
            written.push("NULL".to_owned());
            continue;
        }
        let text: String = value_written(elements, index, session)?;
        let quoted: bool = !nested
            && (text.is_empty()
                || text.eq_ignore_ascii_case("NULL")
                || text.contains(ARRAY_QUOTED)
                || text.contains(ASCII_SPACES));
        written.push(match quoted {
            true => quote(&text, "\\\""),
            false => text,
        });
    }
    Some(format!("{{{}}}", written.join(",")))
}

/// The fields of `fields` at `row` written as `record_out` writes a row: `(a,b)`, a NULL field as nothing, any other quoted when it is empty or holds a parenthesis, comma, quote, backslash or space, its quotes and backslashes doubled.
fn record_written(fields: &[ArrayRef], row: usize, session: &Session) -> Option<String> {
    let mut written: Vec<String> = Vec::with_capacity(fields.len());
    for field in fields {
        if field.is_null(row) {
            written.push(String::new());
            continue;
        }
        let text: String = value_written(field, row, session)?;
        let quoted: bool =
            text.is_empty() || text.contains(RECORD_QUOTED) || text.contains(ASCII_SPACES);
        written.push(match quoted {
            true => quote(&text, "\"\""),
            false => text,
        });
    }
    Some(format!("({})", written.join(",")))
}

/// `text` in double quotes, each quote and backslash written as `escaped_quote` and its own escape: an array element's `\"` and `\\`, a record field's `""` and `\\`.
fn quote(text: &str, escaped_quote: &str) -> String {
    let mut quoted: String = String::with_capacity(text.len() + 2);
    quoted.push('"');
    for character in text.chars() {
        match character {
            '"' => quoted.push_str(escaped_quote),
            '\\' => quoted.push_str("\\\\"),
            other => quoted.push(other),
        }
    }
    quoted.push('"');
    quoted
}
