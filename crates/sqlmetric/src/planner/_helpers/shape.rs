//! The query's own shape, and the final select combining each metric's groups.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::SemanticProject;
use crate::ir::types::Granularity;
use crate::planner::_helpers::rows::{present, quoted};
use crate::planner::models::{MetricQuery, QueryShape, TimeWindow};
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::models::DimensionTarget;

/// Problems with the query's own shape: no metrics, or a column named twice.
pub(crate) fn shape_diagnostics(query: &MetricQuery) -> Vec<Diagnostic> {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if query.metrics.is_empty() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::UnknownReference,
            "the query names no metric".to_owned(),
            None,
        ));
    }
    let mut seen: Vec<&String> = Vec::new();
    for column in query.group_by.iter().chain(&query.metrics) {
        if seen.contains(&column) {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::DuplicateName,
                format!("the query names \"{column}\" twice"),
                None,
            ));
        }
        seen.push(column);
    }
    diagnostics
}

/// `diagnostics` without repeats, in first-seen order.
pub(crate) fn distinct(diagnostics: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut unique: Vec<Diagnostic> = Vec::new();
    for diagnostic in diagnostics {
        if !unique.contains(&diagnostic) {
            unique.push(diagnostic);
        }
    }
    unique
}

/// The group-bys every metric shares, which of them read metric time, and its finest granularity.
pub(crate) fn query_shape(
    project: &SemanticProject,
    query: &MetricQuery,
    (window, default_grain): (TimeWindow, Option<Granularity>),
) -> QueryShape {
    let mut metric_time: Vec<(String, Granularity)> = Vec::new();
    let mut finest: Option<Granularity> = None;
    for reference in &query.group_by {
        if let Ok(DimensionTarget::MetricTime { granularity }) =
            resolve_dimension(project, reference, &[])
        {
            if let Some(grain) = granularity.or(default_grain) {
                metric_time.push((reference.clone(), grain));
            }
            finest = match (finest, granularity.or(default_grain)) {
                (Some(current), Some(read)) => Some(current.min(read)),
                (current, read) => current.or(read),
            };
        }
    }
    QueryShape {
        group_by: query.group_by.clone(),
        metric_time,
        finest,
        default_grain,
        window,
    }
}

/// The final `SELECT` of each `(column, sql)` in `metrics`, over the inputs `b0`.. full outer joined on the group-bys.
pub(crate) fn combined(query: &MetricQuery, inputs: usize, metrics: &[(String, String)]) -> String {
    let names: Vec<String> = (0..inputs).map(|index| format!("b{index}")).collect();
    let mut selected: Vec<String> = Vec::new();
    for reference in &query.group_by {
        let column: String = quoted(reference);
        let reads: Vec<String> = names
            .iter()
            .map(|name| format!("{name}.{column}"))
            .collect();
        selected.push(match reads.as_slice() {
            [one] => format!("{one} AS {column}"),
            _ => format!("COALESCE({}) AS {column}", reads.join(", ")),
        });
    }
    for name in &names {
        selected.push(format!("{name}.{}", quoted(name)));
        selected.push(format!("{name}.{}", quoted(&present(name))));
    }
    let mut from: String = names.first().cloned().unwrap_or_default();
    for (position, name) in names.iter().enumerate().skip(1) {
        if query.group_by.is_empty() {
            from.push_str(&format!("\nCROSS JOIN {name}"));
            continue;
        }
        let earlier: &[String] = names.get(..position).unwrap_or_default();
        let conditions: Vec<String> = query
            .group_by
            .iter()
            .map(|reference| join_condition(earlier, name, &quoted(reference)))
            .collect();
        from.push_str(&format!(
            "\nFULL OUTER JOIN {name} ON {}",
            conditions.join(" AND ")
        ));
    }
    let mut outer: Vec<String> = query.group_by.iter().map(|column| quoted(column)).collect();
    outer.extend(
        metrics
            .iter()
            .map(|(column, sql)| format!("{sql} AS {}", quoted(column))),
    );
    format!(
        "SELECT {}\nFROM (\nSELECT {}\nFROM {from}\n) AS joined",
        outer.join(", "),
        selected.join(", ")
    )
}

/// `name`'s `column` matching the first non-null `column` of the `earlier` metrics.
fn join_condition(earlier: &[String], name: &str, column: &str) -> String {
    let reads: Vec<String> = earlier
        .iter()
        .map(|other| format!("{other}.{column}"))
        .collect();
    let left: String = match reads.as_slice() {
        [one] => one.clone(),
        _ => format!("COALESCE({})", reads.join(", ")),
    };
    format!("{left} IS NOT DISTINCT FROM {name}.{column}")
}
