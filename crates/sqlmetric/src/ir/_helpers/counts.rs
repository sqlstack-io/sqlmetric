//! Counts of time units in phrases.

use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::types::Granularity;

/// A signed count and a unit, written `-1 year`, `30 days` or `30d`, or why `text` is not one.
pub(crate) fn count_and_unit(text: &str) -> Result<(i32, Granularity), String> {
    let text: &str = text.trim();
    let digits_end: usize = text
        .char_indices()
        .find(|(index, character)| !is_count_character(*index, *character))
        .map_or(text.len(), |(index, _)| index);
    let count: i32 = text[..digits_end]
        .parse()
        .map_err(|error| format!("\"{text}\" does not start with a count: {error}"))?;
    let unit_text: &str = text[digits_end..].trim();
    let Some(unit) = parse_granularity(unit_text) else {
        return Err(format!("\"{unit_text}\" is not a time unit"));
    };
    Ok((count, unit))
}

fn is_count_character(index: usize, character: char) -> bool {
    character.is_ascii_digit() || (index == 0 && (character == '+' || character == '-'))
}
