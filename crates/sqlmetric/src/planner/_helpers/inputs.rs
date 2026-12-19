//! The aggregate metric each query metric reads.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Metric, MetricDefinition, SemanticModel, SemanticProject, StageModifiers};
use crate::planner::models::BaseInput;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The aggregate metric `reference` reads through stages without modifiers, gathering their filters.
pub(crate) fn base_input<'project>(
    project: &'project SemanticProject,
    reference: &str,
) -> Result<BaseInput<'project>, Diagnostic> {
    let mut current: &Metric = resolve_metric(project, reference, None).ok_or_else(|| {
        Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("the query names metric \"{reference}\", which is not defined"),
            None,
        )
    })?;
    let mut filters: Vec<String> = Vec::new();
    for _ in 0..=project.metrics.len() {
        if current.stage != StageModifiers::default() {
            return Err(not_yet(current, "a grain, query filter or time modifier"));
        }
        filters.extend(current.filters.iter().cloned());
        match &current.definition {
            MetricDefinition::Aggregate(aggregate) => {
                let model = current
                    .model
                    .as_deref()
                    .and_then(|name| model_named(project, name))
                    .ok_or_else(|| {
                        Diagnostic::error(
                            DiagnosticCode::UnknownReference,
                            format!("metric \"{}\" belongs to no semantic model", current.name),
                            Some(&current.origin),
                        )
                    })?;
                return Ok(BaseInput {
                    column: reference.to_owned(),
                    aggregate,
                    model,
                    filters,
                    origin: &current.origin,
                });
            }
            MetricDefinition::Stage { metric } => {
                current =
                    resolve_metric(project, metric, current.model.as_deref()).ok_or_else(|| {
                        Diagnostic::error(
                            DiagnosticCode::UnknownReference,
                            format!(
                                "metric \"{}\" reads metric \"{metric}\", which is not defined",
                                current.name
                            ),
                            Some(&current.origin),
                        )
                    })?;
            }
            MetricDefinition::Expression { .. } => {
                return Err(not_yet(current, "an expression over metrics"));
            }
        }
    }
    Err(Diagnostic::error(
        DiagnosticCode::MetricCycle,
        format!("metric \"{reference}\" reads itself through its stages"),
        None,
    ))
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
