//! Names two definitions share.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Metric, Origin, SemanticModel, SemanticProject};

/// Models, metrics, views and policies named twice, and model attributes named twice.
pub(crate) fn name_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    let models: Vec<(String, &Origin)> = project
        .semantic_models
        .iter()
        .map(|model| (model.name.clone(), &model.origin))
        .collect();
    let metrics: Vec<(String, &Origin)> = project.metrics.iter().map(scoped_metric).collect();
    let views: Vec<(String, &Origin)> = project
        .views
        .iter()
        .map(|view| (view.name.clone(), &view.origin))
        .collect();
    let policies: Vec<(String, &Origin)> = project
        .row_policies
        .iter()
        .map(|policy| (policy.name.clone(), &policy.origin))
        .collect();
    let attributes: Vec<(String, &Origin)> = project
        .semantic_models
        .iter()
        .flat_map(model_attributes)
        .collect();
    [
        duplicates("semantic model", &models),
        duplicates("metric", &metrics),
        duplicates("semantic view", &views),
        duplicates("row policy", &policies),
        duplicates("entity or dimension", &attributes),
    ]
    .concat()
}

fn scoped_metric(metric: &Metric) -> (String, &Origin) {
    let scoped: String = match &metric.model {
        Some(model) => format!("{model}.{}", metric.name),
        None => metric.name.clone(),
    };
    (scoped, &metric.origin)
}

fn model_attributes(model: &SemanticModel) -> Vec<(String, &Origin)> {
    let entities = model.entities.iter().map(|entity| &entity.name);
    let dimensions = model.dimensions.iter().map(|dimension| &dimension.name);
    entities
        .chain(dimensions)
        .map(|name| (format!("{}.{name}", model.name), &model.origin))
        .collect()
}

fn duplicates(kind: &str, named: &[(String, &Origin)]) -> Vec<Diagnostic> {
    let mut found: Vec<Diagnostic> = Vec::new();
    for (index, (name, origin)) in named.iter().enumerate() {
        if let Some((_, first)) = named[..index].iter().find(|(earlier, _)| earlier == name) {
            found.push(Diagnostic::error(
                DiagnosticCode::DuplicateName,
                format!(
                    "{kind} \"{name}\" is defined twice; first in {} ({})",
                    first.file, first.item
                ),
                Some(origin),
            ));
        }
    }
    found
}
