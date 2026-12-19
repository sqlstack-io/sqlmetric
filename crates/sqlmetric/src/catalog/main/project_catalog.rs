//! `project_catalog`: a project's views, metrics and models in short.

use crate::catalog::_helpers::summaries::{dimension_kind, entity_text, metric_summary};
use crate::catalog::models::{Catalog, ModelSummary, ViewSummary};
use crate::ir::models::{Dimension, SemanticModel, SemanticProject};

/// The views, metrics not marked hidden, and models of `project`, each sorted by name.
pub fn project_catalog(project: &SemanticProject) -> Catalog {
    let mut catalog: Catalog = Catalog {
        views: project
            .views
            .iter()
            .map(|view| ViewSummary {
                name: view.name.clone(),
                description: view.description.clone(),
                metrics: view.metrics.clone(),
                dimensions: view.dimensions.clone(),
            })
            .collect(),
        metrics: project
            .metrics
            .iter()
            .filter(|metric| !metric.hidden)
            .map(metric_summary)
            .collect(),
        semantic_models: project.semantic_models.iter().map(model_summary).collect(),
    };
    catalog
        .views
        .sort_by(|left, right| left.name.cmp(&right.name));
    catalog
        .metrics
        .sort_by(|left, right| left.name.cmp(&right.name));
    catalog
        .semantic_models
        .sort_by(|left, right| left.name.cmp(&right.name));
    catalog
}

fn model_summary(model: &SemanticModel) -> ModelSummary {
    ModelSummary {
        name: model.name.clone(),
        relation: model.relation.clone(),
        entities: model.entities.iter().map(entity_text).collect(),
        dimensions: model.dimensions.iter().map(dimension_text).collect(),
    }
}

fn dimension_text(dimension: &Dimension) -> String {
    format!("{} ({})", dimension.name, dimension_kind(dimension))
}
