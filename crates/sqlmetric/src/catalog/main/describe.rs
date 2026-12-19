//! `describe`: everything about the views, metrics and models a name names.

use crate::catalog::_helpers::details::view_detail;
use crate::catalog::_helpers::summaries::metric_definition_text;
use crate::catalog::models::Detail;
use crate::ir::models::SemanticProject;
use crate::resolve::main::metric_inputs::metric_inputs;
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The view, metric and model `name` names, in that order; empty when it names none.
pub fn describe(project: &SemanticProject, name: &str) -> Vec<Detail> {
    let mut details: Vec<Detail> = Vec::new();
    if let Some(view) = project.views.iter().find(|view| view.name == name) {
        details.push(view_detail(project, view));
    }
    if let Some(metric) = resolve_metric(project, name, None) {
        details.push(Detail::Metric {
            summary: metric_definition_text(metric),
            inputs: metric_inputs(metric).unwrap_or_default(),
            models: metric_models(project, metric),
            metric: Box::new(metric.clone()),
        });
    }
    if let Some(model) = project
        .semantic_models
        .iter()
        .find(|model| model.name == name)
    {
        details.push(Detail::Model(Box::new(model.clone())));
    }
    details
}
