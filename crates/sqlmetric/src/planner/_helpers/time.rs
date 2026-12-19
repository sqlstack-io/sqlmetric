//! The window of metric time a query reads.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::types::Granularity;
use crate::planner::constants::DATE_LENGTH;
use crate::planner::models::{MetricQuery, TimeWindow};

/// The query's start and end times as timestamp literals, or the error for one that is not a date or timestamp.
pub(crate) fn time_window(query: &MetricQuery) -> Result<TimeWindow, Diagnostic> {
    Ok(TimeWindow {
        start: query.start_time.as_deref().map(literal).transpose()?,
        end: query.end_time.as_deref().map(literal).transpose()?,
    })
}

/// Conditions keeping `time`, metric time at granularity `own`, inside `window` widened to whole periods of `granularity`.
pub(crate) fn window_conditions(
    time: &str,
    window: &TimeWindow,
    granularity: Granularity,
    own: Granularity,
) -> Vec<String> {
    let period: &str = granularity_name(granularity);
    let mut conditions: Vec<String> = Vec::new();
    if let Some(start) = &window.start {
        conditions.push(format!("{time} >= DATE_TRUNC('{period}', {start})"));
    }
    if let Some(end) = &window.end {
        conditions.push(format!(
            "{time} <= DATE_TRUNC('{period}', {end}) + {} - {}",
            interval(granularity),
            interval(own)
        ));
    }
    conditions
}

/// `time` moved `periods` units of `unit`, back in time when negative.
pub(crate) fn shifted(time: &str, periods: i32, unit: Granularity) -> String {
    let (sign, units): (&str, u32) = if periods < 0 {
        ("-", periods.unsigned_abs())
    } else {
        ("+", periods.unsigned_abs())
    };
    let (count, word): (u32, String) = match unit {
        Granularity::Quarter => (units.saturating_mul(3), "MONTH".to_owned()),
        other => (units, granularity_name(other).to_uppercase()),
    };
    format!("{time} {sign} INTERVAL {count} {word}")
}

/// One period of `granularity` as a DuckDB interval.
fn interval(granularity: Granularity) -> String {
    match granularity {
        Granularity::Quarter => "INTERVAL 3 MONTH".to_owned(),
        other => format!("INTERVAL 1 {}", granularity_name(other).to_uppercase()),
    }
}

/// `text` as a timestamp literal, when it is a date such as `2025-01-01`, optionally with a time of day.
fn literal(text: &str) -> Result<String, Diagnostic> {
    let date_shaped: bool = text.len() >= DATE_LENGTH
        && text
            .char_indices()
            .take(DATE_LENGTH)
            .all(|(position, character)| match position {
                4 | 7 => character == '-',
                _ => character.is_ascii_digit(),
            });
    let timestamp_characters: bool = text
        .chars()
        .all(|character| character.is_ascii_digit() || "-:. T".contains(character));
    if date_shaped && timestamp_characters {
        Ok(format!("CAST('{text}' AS TIMESTAMP)"))
    } else {
        Err(Diagnostic::error(
            DiagnosticCode::InvalidTime,
            format!("the query's time \"{text}\" is not a date such as 2025-01-31 or a timestamp"),
            None,
        ))
    }
}
