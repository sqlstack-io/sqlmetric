//! `sorted_sql`: a planned query's rows in the order `sqlmetric query` prints them.

use crate::planner::models::PlannedQuery;

/// DuckDB SQL returning `planned`'s rows sorted by its order keys, then by their typed values, each column cast to text when `as_text`. `render_rows` takes the rows of this SQL with `as_text`; without it, the rows keep their types, such as for writing Parquet.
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
    let mut order: Vec<String> = Vec::new();
    for key in &planned.order_by {
        let direction: &str = if key.descending { " DESC" } else { "" };
        order.push(format!(
            "result.\"{}\"{direction}",
            key.name.replace('"', "\"\"")
        ));
    }
    for (column, name) in quoted.iter().zip(&planned.columns) {
        if !planned.order_by.iter().any(|key| &key.name == name) {
            order.push(format!("result.{column}"));
        }
    }
    format!(
        "SELECT {}\nFROM (\n{}\n) AS result\nORDER BY {}",
        selected.join(", "),
        planned.sql,
        order.join(", ")
    )
}
