//! `render_compiled`: a compiled query, as `sqlmetric compile` with query flags prints it.

use crate::planner::models::{DialectSql, PlannedQuery};
use crate::render::_helpers::layout::json_text;
use crate::render::models::CompiledJson;
use crate::render::types::OutputFormat;

/// `written`, the query `planned` in a dialect, in `format`: as text, the query alone, or its setup statements and then the query, each ended by a semicolon for a SQL client to run in order.
pub fn render_compiled(
    planned: &PlannedQuery,
    written: &DialectSql,
    format: OutputFormat,
) -> String {
    match format {
        OutputFormat::Text if !written.output_mapping.is_empty() => format!(
            "-- output_mapping: {}\n{}",
            serde_json::json!(written.output_mapping),
            statements(written)
        ),
        OutputFormat::Text => statements(written),
        OutputFormat::Json => json_text(&CompiledJson {
            columns: &planned.columns,
            dialect: written.dialect,
            metrics: &planned.metrics,
            output_mapping: &written.output_mapping,
            setup: &written.setup,
            sql: &written.sql,
        }),
    }
}

/// The query, or the setup statements and then the query, each ended by a semicolon.
fn statements(written: &DialectSql) -> String {
    if written.setup.is_empty() {
        return format!("{}\n", written.sql);
    }
    written
        .setup
        .iter()
        .chain(std::iter::once(&written.sql))
        .map(|statement| format!("{};\n", statement.trim_end().trim_end_matches(';')))
        .collect::<Vec<String>>()
        .join("\n")
}
