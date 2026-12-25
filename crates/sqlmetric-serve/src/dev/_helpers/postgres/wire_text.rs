//! `postgres_text`: the text-format values of a response's rows rewritten as PostgreSQL writes them where pgwire writes them otherwise. Timestamps, times and intervals drop the trailing zeros of their fractions of a second. A `regproc` is written as its function's name, as PostgreSQL writes it, where `pg_catalog` holds its oid. Floats are written as PostgreSQL writes them for the client's `extra_float_digits`: `2` rather than `2.0`, `Infinity`, and an exponent with a sign and two digits below 1e-4 or from 1e15 (a float4 from 1e6), as in `1e+20`. pgwire writes a negative zero as `0`, and rounds a float to no digits at all when `extra_float_digits` leaves none (a float8 at -15, a float4 from -6), where PostgreSQL keeps one; neither can be told from its text, so both stay as pgwire writes them.

use futures::StreamExt;
use pgwire::api::ClientInfo;
use pgwire::api::Type;
use pgwire::api::results::{FieldFormat, FieldInfo, Response, SendableRowStream};
use pgwire::error::PgWireResult;
use pgwire::messages::data::DataRow;

use crate::dev::_helpers::postgres::recorded_catalog::function_name;
use crate::dev::constants::{
    DEFAULT_FLOAT_DIGITS, DOUBLE_DIGITS, EXPONENT_BELOW, EXTRA_FLOAT_DIGITS_METADATA,
    LEAST_FLOAT_DIGITS, LENGTH_BYTES, SHORTEST_FLOAT_DIGITS, SINGLE_DIGITS,
};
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

/// `text` as PostgreSQL writes a value of `kind`, a float for an `extra_float_digits` of `digits`, a float4 rounded from its own exact value, as `float4out` widens it, rather than the double its shortest text names; none when it is kept, as a float's text already rounded past the largest double is, such as the engine's `1.79769313486232e+308`.
fn rewritten_text(text: &str, kind: TextKind, digits: i8) -> Option<String> {
    let float_digits: i32 = match kind {
        TextKind::Kept => return None,
        TextKind::Fraction => return Some(trimmed_fraction(text)),
        TextKind::Function => {
            return match text.parse::<i32>() {
                Ok(oid) => Some(function_name(oid)),
                Err(_) => None,
            };
        }
        TextKind::Double => DOUBLE_DIGITS,
        TextKind::Single => SINGLE_DIGITS,
    };
    if digits < SHORTEST_FLOAT_DIGITS {
        let value: Result<f64, std::num::ParseFloatError> = match kind {
            TextKind::Single => text.parse::<f32>().map(f64::from),
            _ => text.parse::<f64>(),
        };
        return match value {
            Ok(value)
                if value.is_infinite() && text.contains(|each: char| each.is_ascii_digit()) =>
            {
                None
            }
            Ok(value) => Some(float_text(value, |value: f64| {
                rounded(
                    value,
                    (float_digits + i32::from(digits)).max(LEAST_FLOAT_DIGITS),
                )
            })),
            Err(_) => None,
        };
    }
    match kind {
        TextKind::Single => match text.parse::<f32>() {
            Ok(value) => Some(float_text(f64::from(value), |_| {
                shortest(&format!("{value:e}"), format!("{value}"), float_digits)
            })),
            Err(_) => None,
        },
        _ => match text.parse::<f64>() {
            Ok(value) => Some(float_text(value, |value: f64| {
                shortest(&format!("{value:e}"), format!("{value}"), float_digits)
            })),
            Err(_) => None,
        },
    }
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

/// `value` as PostgreSQL writes a float: `NaN`, `Infinity` or `-Infinity`, or else as `finite` writes it.
fn float_text(value: f64, finite: impl FnOnce(f64) -> String) -> String {
    if value.is_nan() {
        "NaN".to_owned()
    } else if value.is_infinite() && value.is_sign_negative() {
        "-Infinity".to_owned()
    } else if value.is_infinite() {
        "Infinity".to_owned()
    } else {
        finite(value)
    }
}

/// A float's shortest digits, given as Rust's `scientific` and `fixed` forms of them, written as PostgreSQL writes them when `extra_float_digits` is 1 or more: fixed, unless its decimal exponent is below -4 or from `exponent_from`, `DBL_DIG` or `FLT_DIG`, when it takes an exponent with a sign and at least two digits, as in `1e+20` and `1e-07`.
fn shortest(scientific: &str, fixed: String, exponent_from: i32) -> String {
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return fixed;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return fixed;
    };
    if exponent >= EXPONENT_BELOW && exponent < exponent_from {
        return fixed;
    }
    let sign: char = if exponent.is_negative() { '-' } else { '+' };
    format!("{mantissa}e{sign}{:02}", exponent.unsigned_abs())
}

/// `value` rounded to `precision` significant digits, as PostgreSQL writes a float when `extra_float_digits` is below 1, with C's `%g`: fixed, unless its decimal exponent once rounded is below -4 or from `precision`, without trailing zeros.
fn rounded(value: f64, precision: i32) -> String {
    let Ok(decimals) = usize::try_from(precision - 1) else {
        return format!("{value}");
    };
    let scientific: String = format!("{value:.decimals$e}");
    let Some((mantissa, exponent)) = scientific.split_once('e') else {
        return scientific;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return scientific;
    };
    if exponent >= EXPONENT_BELOW && exponent < precision {
        let Ok(decimals) = usize::try_from(precision - 1 - exponent) else {
            return scientific;
        };
        return without_trailing_zeros(&format!("{value:.decimals$}")).to_owned();
    }
    let sign: char = if exponent.is_negative() { '-' } else { '+' };
    format!(
        "{}e{sign}{:02}",
        without_trailing_zeros(mantissa),
        exponent.unsigned_abs()
    )
}

/// `number` without the zeros that end its fraction, nor its decimal point when only zeros follow it.
fn without_trailing_zeros(number: &str) -> &str {
    if number.contains('.') {
        number.trim_end_matches('0').trim_end_matches('.')
    } else {
        number
    }
}
