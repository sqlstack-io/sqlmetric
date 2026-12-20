//! `sorted_sql`: a planned query's rows in the order `sqlmetric query` prints them.

use crate::planner::models::PlannedQuery;

/// DuckDB SQL returning `planned`'s rows sorted by their typed values, each column cast to text when `as_text`. `render_rows` takes the rows of this SQL with `as_text`; without it, the rows keep their types, such as for writing Parquet.
pub fn sorted_sql(planned: &PlannedQuery, as_text: bool) -> String {
    let quoted: Vec<String> = planned
        .columns
        .iter()
        .map(|column| format!("\"{}\"", column.replace('"', "\"\"")))
        .collect();
    let selected: Vec<String> = quoted
        .iter()
        .map(|column| match as_text {
            true => format!("CAST(result.{column} AS VARCHAR) AS {column}"),
            false => format!("result.{column}"),
        })
        .collect();
    let order: Vec<String> = quoted
        .iter()
        .map(|column| format!("result.{column}"))
        .collect();
    format!(
        "SELECT {}\nFROM (\n{}\n) AS result\nORDER BY {}",
        selected.join(", "),
        planned.sql,
        order.join(", ")
    )
}
