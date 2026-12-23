//! The base-10000 digits PostgreSQL's binary `numeric` holds.

use crate::constants::NUMERIC_GROUP_DIGITS;

/// The base-10000 digit `chunk`'s four decimal digits make.
fn group_value(chunk: &[u8]) -> i16 {
    chunk.iter().fold(0, |value: i16, digit: &u8| {
        value * 10 + i16::from(digit - b'0')
    })
}

/// The base-10000 digits of the number whose decimal digits are `whole`, then `fraction`, without leading or trailing zero digits, and the weight of the first: how many base-10000 places it stands left of the point, less one.
pub(crate) fn base_digits(whole: &[u8], fraction: &[u8]) -> (Vec<i16>, i16) {
    let group: usize = NUMERIC_GROUP_DIGITS;
    let leading_zeros: usize = whole
        .iter()
        .take_while(|digit: &&u8| **digit == b'0')
        .count();
    let whole: &[u8] = &whole[leading_zeros..];
    let whole_groups: usize = whole.len().div_ceil(group);
    let mut padded: Vec<u8> = vec![b'0'; whole_groups * group - whole.len()];
    padded.extend_from_slice(whole);
    padded.extend_from_slice(fraction);
    padded.resize(
        padded.len() + fraction.len().div_ceil(group) * group - fraction.len(),
        b'0',
    );
    let mut digits: Vec<i16> = padded.chunks(group).map(group_value).collect();
    let leading: usize = digits
        .iter()
        .take_while(|digit: &&i16| **digit == 0)
        .count();
    digits.drain(..leading);
    while digits.last() == Some(&0) {
        digits.pop();
    }
    let weight: i16 = match digits.is_empty() {
        true => 0,
        false => whole_groups as i16 - 1 - leading as i16,
    };
    (digits, weight)
}
