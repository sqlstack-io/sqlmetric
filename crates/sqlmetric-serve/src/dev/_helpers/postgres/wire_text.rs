//! `postgres_text`: the text-format values of a response's rows rewritten as PostgreSQL writes them where pgwire writes them otherwise. Timestamps, times and intervals drop the trailing zeros of their fractions of a second. A `regproc` is written as its function's name, as PostgreSQL writes it, where `pg_catalog` holds its oid. Floats are written as PostgreSQL writes them for the client's `extra_float_digits`: `2` rather than `2.0`, `Infinity`, and an exponent with a sign and two digits below 1e-4 or from 1e15 (a float4 from 1e6), as in `1e+20`. pgwire writes a negative zero as `0`, and rounds a float to no digits at all when `extra_float_digits` leaves none (a float8 at -15, a float4 from -6), where PostgreSQL keeps one; neither can be told from its text, so both stay as pgwire writes them.

use futures::StreamExt;
use pgwire::api::ClientInfo;
use pgwire::api::Type;
use pgwire::api::results::{FieldFormat, FieldInfo, Response, SendableRowStream};
use pgwire::error::PgWireResult;
use pgwire::messages::data::DataRow;

use crate::dev::_helpers::postgres::recorded_catalog::function_name;
use sqlmetric_engine::{Session, Value, value_text};

use crate::dev::constants::{DEFAULT_FLOAT_DIGITS, EXTRA_FLOAT_DIGITS_METADATA, LENGTH_BYTES};
use crate::dev::models::TextKind;

/// `response` with the text of its rows' timestamps, times, intervals and floats as PostgreSQL writes them, its floats for an `extra_float_digits` of `digits`; binary columns are kept.
pub(crate) fn postgres_text(response: Response, digits: i8) -> Response {
    let Response::Query(mut query) = response else {
        return response;
    };
    let kinds: Vec<TextKind> = query.row_schema.iter().map(kind).collect();
    if kinds.iter().all(|kind: &TextKind| *kind == TextKind::Kept) {
        return Response::Query(query);
    }
    let rows: SendableRowStream =
        std::mem::replace(&mut query.data_rows, Box::pin(futures::stream::empty()));
    query.data_rows =
        Box::pin(rows.map(move |row: PgWireResult<DataRow>| rewritten_row(row, &kinds, digits)));
    Response::Query(query)
}

/// The client's `extra_float_digits`, as pgwire reads it: 1, its default, when it has none or one that is not a number.
pub(crate) fn float_digits(client: &(impl ClientInfo + ?Sized)) -> i8 {
    match client.metadata().get(EXTRA_FLOAT_DIGITS_METADATA) {
        None => DEFAULT_FLOAT_DIGITS,
        Some(digits) => match digits.parse::<i8>() {
            Ok(digits) => digits,
            Err(_) => DEFAULT_FLOAT_DIGITS,
        },
    }
}

/// How `field`'s text is rewritten.
fn kind(field: &FieldInfo) -> TextKind {
    if field.format() != FieldFormat::Text {
        return TextKind::Kept;
    }
    match *field.datatype() {
        Type::TIMESTAMP | Type::TIMESTAMPTZ | Type::TIME | Type::TIMETZ | Type::INTERVAL => {
            TextKind::Fraction
        }
        Type::REGPROC => TextKind::Function,
        Type::FLOAT8 => TextKind::Double,
        Type::FLOAT4 => TextKind::Single,
        Type::FLOAT8_ARRAY => TextKind::FloatArray(true),
        Type::FLOAT4_ARRAY => TextKind::FloatArray(false),
        _ => TextKind::Kept,
    }
}

/// A row of the stream, rewritten as `rewritten` rewrites it; an error is kept.
fn rewritten_row(
    row: PgWireResult<DataRow>,
    kinds: &[TextKind],
    digits: i8,
) -> PgWireResult<DataRow> {
    Ok(rewritten(row?, kinds, digits))
}

/// `row` with each value rewritten as its column's `kinds` says, its floats for `digits`; a row that does not read as `kinds`' values is kept as it is.
fn rewritten(mut row: DataRow, kinds: &[TextKind], digits: i8) -> DataRow {
    let Some(data) = rewritten_values(&row.data, kinds, digits) else {
        return row;
    };
    row.data.clear();
    row.data.extend_from_slice(&data);
    row
}

/// The values of a row's `data`, each a length and its bytes, or a length of -1 for NULL, rewritten as `kinds` says, its floats for `digits`; none when `data` holds other than one value per kind.
fn rewritten_values(data: &[u8], kinds: &[TextKind], digits: i8) -> Option<Vec<u8>> {
    let mut output: Vec<u8> = Vec::with_capacity(data.len());
    let mut rest: &[u8] = data;
    for kind in kinds {
        let (length, after) = rest.split_first_chunk::<LENGTH_BYTES>()?;
        let length: i32 = i32::from_be_bytes(*length);
        let Ok(size) = usize::try_from(length) else {
            output.extend_from_slice(&length.to_be_bytes());
            rest = after;
            continue;
        };
        let (value, after) = after.split_at_checked(size)?;
        rest = after;
        let text: Option<String> = match std::str::from_utf8(value) {
            Ok(text) => rewritten_text(text, *kind, digits),
            Err(_) => None,
        };
        let rewritten: Option<(i32, String)> = match text {
            Some(text) => match i32::try_from(text.len()) {
                Ok(length) => Some((length, text)),
                Err(_) => None,
            },
            None => None,
        };
        match rewritten {
            Some((length, text)) => {
                output.extend_from_slice(&length.to_be_bytes());
                output.extend_from_slice(text.as_bytes());
            }
            None => {
                output.extend_from_slice(&length.to_be_bytes());
                output.extend_from_slice(value);
            }
        }
    }
    rest.is_empty().then_some(output)
}

/// `text` as PostgreSQL writes a value of `kind`, a float for an `extra_float_digits` of `digits`, a float4 rounded from its own exact value, as `float4out` widens it, rather than the double its shortest text names; none when it is kept, as a float's text already rounded past the largest float is, such as the engine's `1.79769313486232e+308`.
fn rewritten_text(text: &str, kind: TextKind, digits: i8) -> Option<String> {
    let float: Value = match kind {
        TextKind::Kept => return None,
        TextKind::Fraction => return Some(trimmed_fraction(text)),
        TextKind::FloatArray(double) => return Some(rewritten_array(text, double, digits)),
        TextKind::Function => {
            return match text.parse::<i32>() {
                Ok(oid) => Some(function_name(oid)),
                Err(_) => None,
            };
        }
        TextKind::Double => match text.parse::<f64>() {
            Ok(value) if !rounded_past_largest(value.is_infinite(), text) => Value::Float8(value),
            _ => return None,
        },
        TextKind::Single => match text.parse::<f32>() {
            Ok(value) if !rounded_past_largest(value.is_infinite(), text) => Value::Float4(value),
            _ => return None,
        },
    };
    let session: Session = Session {
        extra_float_digits: digits,
        time_zone: None,
        iso_styles: true,
        now: 0,
        statement_now: 0,
    };
    value_text(&float, &session)
}

/// `text`, an array of floats as `array_out` writes it, a float8's when `double`, with each element written for `digits` as `rewritten_text` writes a float, so a cursor's rows, written shortest, are rounded once at `FETCH` as PostgreSQL writes them then; its dimensions, braces, commas and NULLs kept.
fn rewritten_array(text: &str, double: bool, digits: i8) -> String {
    let element: TextKind = match double {
        true => TextKind::Double,
        false => TextKind::Single,
    };
    let (dimensions, elements) = match text.starts_with('[') {
        true => text.split_at(text.find('=').map_or(0, |at: usize| at + 1)),
        false => ("", text),
    };
    let mut output: String = dimensions.to_owned();
    let mut token: String = String::new();
    for each in elements.chars() {
        if matches!(each, '{' | '}' | ',') {
            output.push_str(&rewritten_element(&token, element, digits));
            token.clear();
            output.push(each);
        } else {
            token.push(each);
        }
    }
    output.push_str(&rewritten_element(&token, element, digits));
    output
}

/// An array's element `token`, a float of `element`, written for `digits`; an empty token and NULL kept.
fn rewritten_element(token: &str, element: TextKind, digits: i8) -> String {
    match token {
        "" | "NULL" => token.to_owned(),
        _ => rewritten_text(token, element, digits).unwrap_or_else(|| token.to_owned()),
    }
}

/// Whether `text`, a float's, reads as `infinite` only because it was rounded past the largest float: it names a number, where pgwire writes an infinity as `inf`.
fn rounded_past_largest(infinite: bool, text: &str) -> bool {
    infinite && text.contains(|each: char| each.is_ascii_digit())
}

/// `text` with the trailing zeros of its fraction of a second dropped, and its decimal point too when only zeros follow it, as in `13:45:01.500000` to `13:45:01.5` and `13:45:01.000000` to `13:45:01`. The fraction is looked for after the time's first colon, since the German DateStyle writes the date with points, as in `10.10.2024 13:45:01.500000`; an ISO 8601 interval, as in `PT1.500000S`, has no colon.
fn trimmed_fraction(text: &str) -> String {
    let time: usize = text.find(':').unwrap_or(0);
    let Some(point) = text[time..].find('.').map(|point: usize| time + point) else {
        return text.to_owned();
    };
    let (whole, fraction) = text.split_at(point);
    let Some(digits) = fraction.strip_prefix('.') else {
        return text.to_owned();
    };
    let end: usize = digits
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(digits.len());
    let (digits, after) = digits.split_at(end);
    let kept: &str = digits.trim_end_matches('0');
    if kept.is_empty() {
        format!("{whole}{after}")
    } else {
        format!("{whole}.{kept}{after}")
    }
}
