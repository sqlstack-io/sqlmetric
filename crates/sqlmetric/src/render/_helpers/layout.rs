//! Indented tables, plurals and JSON text.

use std::fmt::Write as _;

use serde::Serialize;

/// `value` as indented JSON with a final newline.
pub(crate) fn json_text(value: &impl Serialize) -> String {
    match serde_json::to_string_pretty(value) {
        Ok(text) => format!("{text}\n"),
        Err(error) => format!("{{\"error\": \"{error}\"}}\n"),
    }
}

/// `1 metric`, `2 metrics`.
pub(crate) fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

/// Two spaces and `description`, or nothing.
pub(crate) fn describe_suffix(description: Option<&str>) -> String {
    description.map_or_else(String::new, |description| format!("  {description}"))
}

/// The widest cell of `column` in `rows`.
fn column_width(rows: &[Vec<String>], column: usize) -> usize {
    rows.iter()
        .filter_map(|row| row.get(column))
        .map(String::len)
        .max()
        .unwrap_or(0)
}

/// `rows` indented by `indent` spaces, each column but the last padded to its widest cell.
pub(crate) fn table(rows: &[Vec<String>], indent: usize) -> String {
    let columns: usize = rows.iter().map(Vec::len).max().unwrap_or(0);
    let widths: Vec<usize> = (0..columns)
        .map(|column| column_width(rows, column))
        .collect();
    let mut text: String = String::new();
    for row in rows {
        let cells: Vec<String> = row
            .iter()
            .zip(&widths)
            .enumerate()
            .map(|(column, (cell, width))| {
                if column + 1 == row.len() {
                    cell.clone()
                } else {
                    format!("{cell:width$}")
                }
            })
            .collect();
        let _ = writeln!(text, "{:indent$}{}", "", cells.join("  ").trim_end());
    }
    if rows.is_empty() {
        let _ = writeln!(text, "{:indent$}(none)", "");
    }
    text
}
