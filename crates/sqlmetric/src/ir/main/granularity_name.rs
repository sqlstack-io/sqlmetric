//! `granularity_name`: the word a granularity is written as.

use crate::ir::types::Granularity;

/// The word `granularity` is written as in definitions and dimension references, such as `month`.
pub fn granularity_name(granularity: Granularity) -> &'static str {
    match granularity {
        Granularity::Nanosecond => "nanosecond",
        Granularity::Microsecond => "microsecond",
        Granularity::Millisecond => "millisecond",
        Granularity::Second => "second",
        Granularity::Minute => "minute",
        Granularity::Hour => "hour",
        Granularity::Day => "day",
        Granularity::Week => "week",
        Granularity::Month => "month",
        Granularity::Quarter => "quarter",
        Granularity::Year => "year",
    }
}
