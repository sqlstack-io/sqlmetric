//! The query's own shape, and the final select combining each metric's groups.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::SemanticProject;
use crate::ir::types::{Grain, Granularity};
use crate::planner::_helpers::rows::{present, quoted};
use crate::planner::_helpers::view::key_part;
use crate::planner::models::{BaseInput, MetricQuery, QueryShape, TimeWindow};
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
        spine_filters: Vec::new(),
    }
}

/// The final `SELECT` of each `(column, sql)` in `metrics`, over the inputs `b0`.. full outer joined on the group-bys.
pub(crate) fn combined(
    query: &MetricQuery,
    input_columns: &[Vec<String>],
    metrics: &[(String, String)],
) -> String {
    let names: Vec<String> = (0..input_columns.len())
        .map(|index| format!("b{index}"))
        .collect();
    let full_grain = |index: &usize| input_columns[*index].len() == query.group_by.len();
    let (full, regrouped): (Vec<usize>, Vec<usize>) = (0..names.len()).partition(full_grain);
    let full_names: Vec<String> = full.iter().map(|index| names[*index].clone()).collect();
    let mut selected: Vec<String> = Vec::new();
    for reference in &query.group_by {
        let column: String = quoted(reference);
        let reads: Vec<String> = full_names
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
    let mut from: String = full_names.first().cloned().unwrap_or_default();
    for (position, name) in full_names.iter().enumerate().skip(1) {
        if query.group_by.is_empty() {
            from.push_str(&format!("\nCROSS JOIN {name}"));
            continue;
        }
        let earlier: &[String] = full_names.get(..position).unwrap_or_default();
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
    for index in regrouped {
        let name: &str = &names[index];
        let conditions: Vec<String> = input_columns[index]
            .iter()
            .map(|reference| join_condition(&full_names, name, &quoted(reference)))
            .collect();
        from.push_str(&match conditions.is_empty() {
            true => format!("\nCROSS JOIN {name}"),
            false => format!("\nLEFT JOIN {name} ON {}", conditions.join(" AND ")),
        });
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

/// Whether `reference`, read from `home`, names the same dimension as one of `names` at any grain, such as `metric_time__month` for `metric_time` or `order__channel` for `orders.channel`; a composite key part, such as `order_line__order_id`, reads its entity.
pub(crate) fn reads_any(
    project: &SemanticProject,
    home: &[&str],
    (reference, names): (&str, &[String]),
) -> bool {
    if names.iter().any(|name| name == reference) {
        return true;
    }
    let Ok(read) = resolve_dimension(project, reference, home) else {
        return key_part(project, reference, home)
            .is_some_and(|(entity, _)| reads_any(project, home, (&entity, names)));
    };
    names.iter().any(
        |name| match (resolve_dimension(project, name, home), &read) {
            (Ok(DimensionTarget::MetricTime { .. }), DimensionTarget::MetricTime { .. }) => true,
            (
                Ok(DimensionTarget::Model {
                    model,
                    name,
                    entity_path,
                    ..
                }),
                DimensionTarget::Model {
                    model: read_model,
                    name: read_name,
                    entity_path: read_path,
                    ..
                },
            ) => {
                model == *read_model
                    && name == *read_name
                    && (entity_path == *read_path || entity_path.is_empty() || read_path.is_empty())
            }
            _ => false,
        },
    )
}

/// The query's `group_by` columns `input` is grouped by and joined on, as its grain keeps them.
pub(crate) fn input_columns(
    project: &SemanticProject,
    input: &BaseInput<'_>,
    group_by: &[String],
) -> Vec<String> {
    let home: &[&str] = &[input.model.name.as_str()];
    group_by
        .iter()
        .filter(|reference| match &input.grain {
            Some(Grain::KeepOnly(names)) => reads_any(project, home, (reference, names)),
            Some(Grain::Exclude(names)) => !reads_any(project, home, (reference, names)),
            Some(Grain::Include { .. }) | None => true,
        })
        .cloned()
        .collect()
}

/// The group-bys each input is grouped by and joined on, and the error when every input drops one, which leaves no rows to report each group on.
pub(crate) fn inputs_grouping(
    project: &SemanticProject,
    query: &MetricQuery,
    inputs: &[&BaseInput<'_>],
) -> (Vec<Vec<String>>, Option<Diagnostic>) {
    let columns_read: Vec<Vec<String>> = inputs
        .iter()
        .map(|input| input_columns(project, input, &query.group_by))
        .collect();
    let full: bool = columns_read
        .iter()
        .any(|columns| columns.len() == query.group_by.len());
    let problem: Option<Diagnostic> = (!columns_read.is_empty() && !full).then(|| {
        Diagnostic::error(
            DiagnosticCode::Unsupported,
            "every metric of the query changes its grain to drop a group-by, so no metric gives the \
             query's groups; add a metric at the query's grain"
                .to_owned(),
            None,
        )
    });
    (columns_read, problem)
}

/// `shape` grouped by `group_by` instead, with the same window, widened to the query's finest grain as every other input's is.
pub(crate) fn regrouped(
    project: &SemanticProject,
    shape: &QueryShape,
    group_by: Vec<String>,
) -> QueryShape {
    let query: MetricQuery = MetricQuery {
        group_by,
        ..MetricQuery::default()
    };
    QueryShape {
        finest: shape.finest,
        ..query_shape(project, &query, (shape.window.clone(), shape.default_grain))
    }
}
