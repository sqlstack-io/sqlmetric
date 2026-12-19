//! `parse_aggregation`: the aggregation an `agg` word names.

use crate::ir::models::AggregationWord;
use crate::ir::types::Aggregation;

/// The aggregation `word` names; `percentile` takes its percentile and options.
pub fn parse_aggregation(word: &AggregationWord<'_>) -> Result<Aggregation, String> {
    Ok(match word.agg {
        "sum" => Aggregation::Sum,
        "sum_boolean" => Aggregation::SumBoolean,
        "count" => Aggregation::Count,
        "count_distinct" => Aggregation::CountDistinct,
        "min" => Aggregation::Min,
        "max" => Aggregation::Max,
        "average" | "avg" => Aggregation::Average,
        "median" => Aggregation::Median,
        "percentile" => match word.percentile {
            Some(value) if (0.0..=1.0).contains(&value) => Aggregation::Percentile {
                percentile: value,
                discrete: word.discrete,
                approximate: word.approximate,
            },
            Some(value) => return Err(format!("percentile {value} is not between 0 and 1")),
            None => return Err("agg = \"percentile\" needs a percentile".to_owned()),
        },
        other => {
            return Err(format!(
                "unknown agg \"{other}\"; expected sum, sum_boolean, count, count_distinct, \
                 min, max, average, median or percentile"
            ));
        }
    })
}
