//! `render_export`: the statements that write a view's export, as `sqlmetric compile --view <view> --export` prints them.

use crate::planner::models::PlannedExport;
use crate::render::_helpers::layout::json_text;
use crate::render::models::ExportJson;
use crate::render::types::OutputFormat;

/// `planned` in `format`: as text, its statements each ended by a semicolon.
pub fn render_export(planned: &PlannedExport, format: OutputFormat) -> String {
    match format {
        OutputFormat::Text => format!("{};\n", planned.statements.join(";\n")),
        OutputFormat::Json => json_text(&ExportJson {
            columns: &planned.query.columns,
            materialized: planned.materialized,
            reads: &planned.query.reads,
            relation: &planned.relation,
            sql: &planned.query.sql,
            statements: &planned.statements,
            view: &planned.view,
        }),
    }
}
