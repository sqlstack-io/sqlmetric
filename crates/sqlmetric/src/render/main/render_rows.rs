//! `render_rows`: a query's rows, as `sqlmetric query` prints them.

use crate::planner::models::PlannedQuery;
use crate::render::_helpers::rows::{csv, json_rows, table};
use crate::render::types::RowFormat;

/// `rows`, the text values `sorted_sql(planned, true)` returns with nulls as `None`, in `format`.
pub fn render_rows(
    planned: &PlannedQuery,
    rows: &[Vec<Option<String>>],
    format: RowFormat,
) -> String {
    match format {
        RowFormat::Table => table(&planned.columns, rows),
        RowFormat::Csv => csv(&planned.columns, rows),
        RowFormat::Json => json_rows(planned, rows),
    }
}
