//! Metric trees: the aggregate inputs they share, and the SQL computing each tree from them.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::rename_references::rename_references;
use crate::ir::models::SemanticProject;
use crate::ir::types::Granularity;
use crate::planner::_helpers::inputs::query_metric;
use crate::planner::_helpers::rows::{home_time, present, quoted};
use crate::planner::models::{BaseInput, MetricNode};
use crate::resolve::main::resolve_metric::resolve_metric;

/// The aggregate inputs `nodes` read, each once, in first-read order.
pub(crate) fn shared_inputs<'tree, 'project>(
    nodes: &'tree [MetricNode<'project>],
) -> Vec<&'tree BaseInput<'project>> {
    let mut inputs: Vec<&BaseInput<'project>> = Vec::new();
    let mut pending: Vec<&MetricNode<'project>> = nodes.iter().rev().collect();
    while let Some(node) = pending.pop() {
        match node {
            MetricNode::Base(input) => {
                if !inputs.contains(&input) {
                    inputs.push(input);
                }
            }
            MetricNode::Expression { inputs: read, .. } => {
                pending.extend(read.iter().rev().map(|(_, child)| child));
            }
        }
    }
    inputs
}

/// The SQL computing `node` from the columns `b<i>` holding each of `inputs`; null on groups none of its inputs has.
pub(crate) fn node_sql(
    node: &MetricNode<'_>,
    inputs: &[&BaseInput<'_>],
) -> Result<String, Diagnostic> {
    match node {
        MetricNode::Base(input) => {
            let index: usize = inputs
                .iter()
                .position(|candidate| *candidate == input)
                .unwrap_or_default();
            let column: String = quoted(&format!("b{index}"));
            Ok(
                match input.fill.as_ref().and_then(|fill| fill.value.as_ref()) {
                    Some(value) => format!("COALESCE({column}, {value})"),
                    None => column,
                },
            )
        }
        MetricNode::Expression { expr, inputs: read } => {
            let mut renames: Vec<(String, String)> = Vec::new();
            for (name, child) in read {
                renames.push((name.clone(), format!("({})", node_sql(child, inputs)?)));
            }
            let sql: String = rename_references(expr, &renames).map_err(|error| {
                Diagnostic::error(
                    DiagnosticCode::InvalidExpression,
                    format!("expression \"{expr}\" is not valid SQL: {error}"),
                    None,
                )
            })?;
            let guards: Vec<String> = leaf_indices(node, inputs)
                .iter()
                .map(|index| quoted(&present(&format!("b{index}"))))
                .collect();
            Ok(if guards.is_empty() {
                sql
            } else {
                format!("CASE WHEN {} THEN {sql} END", guards.join(" OR "))
            })
        }
    }
}

/// The tree each of `metrics` reads under the query's `filters`, the first `view_filters` of them its view's, and the errors of those that resolve to none.
pub(crate) fn metric_trees<'project>(
    project: &'project SemanticProject,
    (metrics, filters): (&[String], &[String]),
    view_filters: usize,
) -> (Vec<MetricNode<'project>>, Vec<Diagnostic>) {
    let mut nodes: Vec<MetricNode<'project>> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for reference in metrics {
        match query_metric(project, reference, (filters, view_filters)) {
            Ok(node) => nodes.push(node),
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    (nodes, diagnostics)
}

/// The grain an ungrained `metric_time` takes in a query of `metrics`, read as `nodes`, as MetricFlow defaults it: the largest of each metric's own `time_granularity`, else of day and the coarsest grain among the metric's inputs' own time dimensions, a derived metric's inputs' own settings ignored; none when no input has a time dimension. With the errors of inputs whose time is invalid.
pub(crate) fn default_grain(
    project: &SemanticProject,
    metrics: &[String],
    nodes: &[MetricNode<'_>],
) -> (Option<Granularity>, Vec<Diagnostic>) {
    let mut grain: Option<Granularity> = None;
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for (reference, node) in metrics.iter().zip(nodes) {
        let mut coarsest: Option<Granularity> = None;
        for input in shared_inputs(std::slice::from_ref(node)) {
            match home_time(input) {
                Ok(time) => coarsest = coarsest.max(time.map(|(_, own)| own)),
                Err(diagnostic) => diagnostics.push(diagnostic),
            }
        }
        let own: Option<Granularity> =
            resolve_metric(project, reference, None).and_then(|metric| metric.time_granularity);
        grain = grain.max(own.or(coarsest.map(|coarsest| coarsest.max(Granularity::Day))));
    }
    (grain, diagnostics)
}

/// Each query metric's column and the SQL computing it, and the errors of expressions that do not rewrite.
pub(crate) fn metric_columns(
    metrics: &[String],
    nodes: &[MetricNode<'_>],
    inputs: &[&BaseInput<'_>],
) -> (Vec<(String, String)>, Vec<Diagnostic>) {
    let mut columns: Vec<(String, String)> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for (reference, node) in metrics.iter().zip(nodes) {
        match node_sql(node, inputs) {
            Ok(sql) => columns.push((reference.clone(), sql)),
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    (columns, diagnostics)
}

/// The positions in `inputs` of the aggregate inputs under `node`, each once.
fn leaf_indices(node: &MetricNode<'_>, inputs: &[&BaseInput<'_>]) -> Vec<usize> {
    let leaves: Vec<&BaseInput<'_>> = shared_inputs(std::slice::from_ref(node));
    let mut indices: Vec<usize> = Vec::new();
    for leaf in leaves {
        if let Some(index) = inputs.iter().position(|input| *input == leaf) {
            indices.push(index);
        }
    }
    indices
}
