//! Aggregate functions in DuckDB SQL.

use crate::ir::types::Aggregation;

/// `agg` applied to `value`, as MetricFlow writes it for DuckDB.
pub(crate) fn aggregate_sql(agg: Aggregation, value: &str) -> String {
    match agg {
        Aggregation::Sum => format!("SUM({value})"),
        Aggregation::SumBoolean => format!("SUM(CASE WHEN {value} THEN 1 ELSE 0 END)"),
        Aggregation::Count => format!("SUM(CASE WHEN {value} IS NOT NULL THEN 1 ELSE 0 END)"),
        Aggregation::CountDistinct => format!("COUNT(DISTINCT {value})"),
        Aggregation::Min => format!("MIN({value})"),
        Aggregation::Max => format!("MAX({value})"),
        Aggregation::Average => format!("AVG({value})"),
        Aggregation::Median => format!("PERCENTILE_CONT(0.5) WITHIN GROUP (ORDER BY {value})"),
        Aggregation::Percentile {
            percentile,
            discrete,
            approximate,
        } => match (approximate, discrete) {
            (true, _) => format!("APPROX_QUANTILE({value}, {percentile})"),
            (false, true) => {
                format!("PERCENTILE_DISC({percentile}) WITHIN GROUP (ORDER BY {value})")
            }
            (false, false) => {
                format!("PERCENTILE_CONT({percentile}) WITHIN GROUP (ORDER BY {value})")
            }
        },
    }
}
