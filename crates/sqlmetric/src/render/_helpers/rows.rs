//! Query rows as a table, CSV or JSON.

use serde_json::Value;

use crate::planner::models::PlannedQuery;

/// The rows as aligned columns under a header and a rule.
pub(crate) fn table(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut widths: Vec<usize> = columns
        .iter()
        .map(|column| column.chars().count())
        .collect();
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.as_deref().unwrap_or_default().chars().count());
        }
    }
    let mut text: String = aligned(
        &columns.iter().map(String::as_str).collect::<Vec<_>>(),
        &widths,
    );
    let rules: Vec<String> = widths.iter().map(|width| "-".repeat(*width)).collect();
    text.push_str(&aligned(
        &rules.iter().map(String::as_str).collect::<Vec<_>>(),
        &widths,
    ));
    for row in rows {
        let cells: Vec<&str> = row
            .iter()
            .map(|cell| cell.as_deref().unwrap_or_default())
            .collect();
        text.push_str(&aligned(&cells, &widths));
    }
    text
}

/// One table line: each cell padded to its column's width.
fn aligned(cells: &[&str], widths: &[usize]) -> String {
    let padded: Vec<String> = cells
        .iter()
        .zip(widths)
        .map(|(cell, width)| format!("{cell:<width$}"))
        .collect();
    format!("{}\n", padded.join("  ").trim_end())
}

/// The rows as CSV under a header row; nulls are empty.
pub(crate) fn csv(columns: &[String], rows: &[Vec<Option<String>>]) -> String {
    let mut text: String = csv_line(columns.iter().map(String::as_str));
    for row in rows {
        text.push_str(&csv_line(
            row.iter().map(|cell| cell.as_deref().unwrap_or_default()),
        ));
    }
    text
}

/// One CSV line, quoting the fields that need it.
fn csv_line<'cell>(cells: impl Iterator<Item = &'cell str>) -> String {
    let fields: Vec<String> = cells
        .map(|cell| {
            if cell.contains([',', '"', '\n', '\r']) {
                format!("\"{}\"", cell.replace('"', "\"\""))
            } else {
                cell.to_owned()
            }
        })
        .collect();
    format!("{}\n", fields.join(","))
}

/// The rows as a JSON array of objects, keys in the query's column order.
pub(crate) fn json_rows(planned: &PlannedQuery, rows: &[Vec<Option<String>>]) -> String {
    let objects: Vec<String> = rows
        .iter()
        .map(|row| json_object(&planned.columns, &planned.metrics, row))
        .collect();
    if objects.is_empty() {
        return "[]\n".to_owned();
    }
    format!("[\n  {}\n]\n", objects.join(",\n  "))
}

/// One row as a JSON object on one line.
fn json_object(columns: &[String], metrics: &[String], row: &[Option<String>]) -> String {
    let pairs: Vec<String> = columns
        .iter()
        .zip(row)
        .map(|(column, cell)| {
            format!(
                "{}: {}",
                Value::from(column.as_str()),
                json_cell(cell.as_deref(), metrics.contains(column))
            )
        })
        .collect();
    format!("{{{}}}", pairs.join(", "))
}

/// A cell as JSON: null, a number for a metric value a JSON number holds exactly, otherwise text.
fn json_cell(cell: Option<&str>, metric: bool) -> Value {
    match cell {
        None => Value::Null,
        Some(text) if metric => exact_number(text).unwrap_or_else(|| Value::from(text)),
        Some(text) => Value::from(text),
    }
}

/// `text` as a JSON number when an integer or a double holds it exactly, such as 258720.70 or DuckDB's 1e+20 but not 0.1234567890123456789.
fn exact_number(text: &str) -> Option<Value> {
    let digits: &str = if text.contains('.') {
        text.trim_end_matches('0').trim_end_matches('.')
    } else {
        text
    };
    match (text.parse::<i64>(), text.parse::<f64>()) {
        (Ok(integer), _) => Some(Value::from(integer)),
        (_, Ok(float))
            if float.is_finite() && (text.contains(['e', 'E']) || float.to_string() == digits) =>
        {
            Some(Value::from(float))
        }
        _ => None,
    }
}
