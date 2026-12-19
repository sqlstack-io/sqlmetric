//! The tree of metrics each query metric reads, down to the aggregate metrics at its leaves.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::ir::models::{Metric, MetricDefinition, SemanticModel, SemanticProject, StageModifiers};
use crate::planner::models::{BaseInput, MetricNode};
use crate::resolve::main::resolve_metric::resolve_metric;

/// The metrics the query metric `reference` reads, as a tree of expressions over aggregate metrics.
pub(crate) fn query_metric<'project>(
    project: &'project SemanticProject,
    reference: &str,
) -> Result<MetricNode<'project>, Diagnostic> {
    let metric: &Metric = resolve_metric(project, reference, None).ok_or_else(|| {
        Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("the query names metric \"{reference}\", which is not defined"),
            None,
        )
    })?;
    metric_node(project, metric, (Vec::new(), project.metrics.len()))
}

/// The tree `metric` reads, its filters added to `inherited`, at most `depth` metrics deep.
fn metric_node<'project>(
    project: &'project SemanticProject,
    metric: &'project Metric,
    (inherited, depth): (Vec<String>, usize),
) -> Result<MetricNode<'project>, Diagnostic> {
    if depth == 0 {
        return Err(Diagnostic::error(
            DiagnosticCode::MetricCycle,
            format!("metric \"{}\" reads itself", metric.name),
            Some(&metric.origin),
        ));
    }
    if metric.stage != StageModifiers::default() {
        return Err(not_yet(metric, "a grain, query filter or time modifier"));
    }
    let mut filters: Vec<String> = inherited;
    filters.extend(metric.filters.iter().cloned());
    match &metric.definition {
        MetricDefinition::Aggregate(aggregate) => {
            let model: &SemanticModel = metric
                .model
                .as_deref()
                .and_then(|name| model_named(project, name))
                .ok_or_else(|| {
                    Diagnostic::error(
                        DiagnosticCode::UnknownReference,
                        format!("metric \"{}\" belongs to no semantic model", metric.name),
                        Some(&metric.origin),
                    )
                })?;
            Ok(MetricNode::Base(BaseInput {
                metric: format!("{}.{}", model.name, metric.name),
                aggregate,
                model,
                filters,
                origin: &metric.origin,
            }))
        }
        MetricDefinition::Stage { metric: input } => {
            let read: &Metric = read_metric(project, metric, input)?;
            metric_node(project, read, (filters, depth - 1))
        }
        MetricDefinition::Expression { expr } => {
            let references = expression_references(expr).map_err(|error| {
                Diagnostic::error(
                    DiagnosticCode::InvalidExpression,
                    format!(
                        "metric \"{}\" has expression \"{expr}\", which is not valid SQL: {error}",
                        metric.name
                    ),
                    Some(&metric.origin),
                )
            })?;
            let mut inputs: Vec<(String, MetricNode<'project>)> = Vec::new();
            for reference in references {
                let dotted: String = reference.dotted();
                let read: &Metric = read_metric(project, metric, &dotted)?;
                let node: MetricNode<'project> =
                    metric_node(project, read, (filters.clone(), depth - 1))?;
                inputs.push((dotted, node));
            }
            Ok(MetricNode::Expression {
                expr: expr.clone(),
                inputs,
            })
        }
    }
}

/// The metric `reference` that `metric` reads, looked up among its model's metrics first.
fn read_metric<'project>(
    project: &'project SemanticProject,
    metric: &Metric,
    reference: &str,
) -> Result<&'project Metric, Diagnostic> {
    resolve_metric(project, reference, metric.model.as_deref()).ok_or_else(|| {
        Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!(
                "metric \"{}\" reads metric \"{reference}\", which is not defined",
                metric.name
            ),
            Some(&metric.origin),
        )
    })
}

/// The error for a metric whose definition the planner cannot write SQL for yet.
fn not_yet(metric: &Metric, what: &str) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::Unsupported,
        format!(
            "metric \"{}\" is {what}, which the query planner does not support yet",
            metric.name
        ),
        Some(&metric.origin),
    )
}

/// The semantic model named `name`.
pub(crate) fn model_named<'project>(
    project: &'project SemanticProject,
    name: &str,
) -> Option<&'project SemanticModel> {
    project
        .semantic_models
        .iter()
        .find(|model| model.name == name)
}
