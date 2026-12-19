//! `parse_granularity`: the granularity a word names.

use crate::ir::types::Granularity;

/// The granularity a word such as `day`, `days` or `d` names.
pub fn parse_granularity(word: &str) -> Option<Granularity> {
    let word: String = word.trim().to_ascii_lowercase();
    let singular: &str = word.strip_suffix('s').unwrap_or(&word);
    Some(match singular {
        "nanosecond" => Granularity::Nanosecond,
        "microsecond" => Granularity::Microsecond,
        "millisecond" => Granularity::Millisecond,
        "second" => Granularity::Second,
        "minute" => Granularity::Minute,
        "hour" | "h" => Granularity::Hour,
        "day" | "d" => Granularity::Day,
        "week" | "w" => Granularity::Week,
        "month" => Granularity::Month,
        "quarter" => Granularity::Quarter,
        "year" | "y" => Granularity::Year,
        _ => return None,
    })
}
