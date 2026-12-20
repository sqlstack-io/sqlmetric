//! `parse_time_shift`: the time shift a phrase names.

use crate::ir::_helpers::counts::count_and_unit;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::types::{Granularity, TimeShift};

/// The time shift a phrase such as `-1 year`, `ytd`, `rolling 30 days`, `start of month` or `cumulative` names.
pub fn parse_time_shift(phrase: &str) -> Result<TimeShift, String> {
    let phrase: String = phrase.trim().to_ascii_lowercase();
    let to_date: Option<Granularity> = match phrase.as_str() {
        "cumulative" => return Ok(TimeShift::Cumulative),
        "wtd" => Some(Granularity::Week),
        "mtd" => Some(Granularity::Month),
        "qtd" => Some(Granularity::Quarter),
        "ytd" => Some(Granularity::Year),
        _ => None,
    };
    if let Some(grain) = to_date {
        return Ok(TimeShift::ToDate(grain));
    }
    let unknown: String = format!(
        "unknown time_shift \"{phrase}\"; expected an offset such as \"-1 year\", wtd, mtd, \
         qtd, ytd, a window such as \"rolling 30 days\", a period start such as \"start of month\", \
         or cumulative"
    );
    if let Some(unit) = phrase.strip_prefix("start of ") {
        return parse_granularity(unit)
            .map(TimeShift::StartOf)
            .ok_or_else(|| format!("{unknown}: \"{unit}\" is not a time unit"));
    }
    if let Some(window) = phrase.strip_prefix("rolling ") {
        let (count, unit): (i32, Granularity) =
            count_and_unit(window).map_err(|problem| format!("{unknown}: {problem}"))?;
        return match u32::try_from(count) {
            Ok(periods) if periods > 0 => Ok(TimeShift::Rolling { periods, unit }),
            Ok(_) | Err(_) => Err(format!(
                "a rolling window needs a positive length, not {count}"
            )),
        };
    }
    match count_and_unit(&phrase) {
        Ok((0, _)) => Err("a time_shift offset of 0 reads the same period; remove it".to_owned()),
        Ok((periods, unit)) => Ok(TimeShift::Offset { periods, unit }),
        Err(problem) => Err(format!("{unknown}: {problem}")),
    }
}
