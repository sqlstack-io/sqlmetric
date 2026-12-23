//! `numeric_binary`: a `numeric`'s text as PostgreSQL 17's binary `numeric`, as its `numeric_send` writes it.

use crate::constants::{
    NUMERIC_HEADER_BYTES, NUMERIC_NEGATIVE, NUMERIC_POSITIVE, NUMERIC_SPECIAL_SIGNS,
};
use crate::wire::_helpers::base_digits::base_digits;

/// `text`, a `numeric` as PostgreSQL writes it, such as `-12.50`, as PostgreSQL's binary `numeric`: its count of base-10000 digits, the weight of the first, its sign, its display scale, and the digits, or none for `NaN`, `Infinity` and `-Infinity` beside their sign words; none when `text` is no such number. A `numeric` dev writes has at most a few dozen digits, so each count fits its 16 bits.
pub fn numeric_binary(text: &[u8]) -> Option<Vec<u8>> {
    if let Some((_, sign)) = NUMERIC_SPECIAL_SIGNS.iter().find(|(name, _)| *name == text) {
        return Some(
            [0u16, 0, *sign, 0]
                .iter()
                .flat_map(|word| word.to_be_bytes())
                .collect(),
        );
    }
    let (negative, unsigned): (bool, &[u8]) = match text.split_first() {
        Some((b'-', unsigned)) => (true, unsigned),
        _ => (false, text),
    };
    let mut halves = unsigned.splitn(2, |byte: &u8| *byte == b'.');
    let whole: &[u8] = halves.next().unwrap_or_default();
    let fraction: &[u8] = halves.next().unwrap_or_default();
    if whole.is_empty() || !whole.iter().chain(fraction).all(u8::is_ascii_digit) {
        return None;
    }
    let (digits, weight): (Vec<i16>, i16) = base_digits(whole, fraction);
    let sign: u16 = match negative && !digits.is_empty() {
        true => NUMERIC_NEGATIVE,
        false => NUMERIC_POSITIVE,
    };
    let mut bytes: Vec<u8> = Vec::with_capacity(NUMERIC_HEADER_BYTES + 2 * digits.len());
    bytes.extend_from_slice(&(digits.len() as i16).to_be_bytes());
    bytes.extend_from_slice(&weight.to_be_bytes());
    bytes.extend_from_slice(&sign.to_be_bytes());
    bytes.extend_from_slice(&(fraction.len() as u16).to_be_bytes());
    for digit in digits {
        bytes.extend_from_slice(&digit.to_be_bytes());
    }
    Some(bytes)
}
