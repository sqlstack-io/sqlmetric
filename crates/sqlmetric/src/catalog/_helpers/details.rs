//! The detail of a view.

use crate::catalog::_helpers::summaries::{dimension_kind, metric_summary};
use crate::catalog::models::{Detail, DimensionDetail, MetricSummary};
use crate::ir::models::{Dimension, Metric, SemanticModel, SemanticProject, SemanticView};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::resolve::models::DimensionTarget;

/// Everything about `view`: its metrics in short and where each dimension comes from.
pub(crate) fn view_detail(project: &SemanticProject, view: &SemanticView) -> Detail {
    let metrics: Vec<&Metric> = view
        .metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .collect();
    let home: Vec<String> = metrics
        .iter()
        .flat_map(|metric| metric_models(project, metric))
        .collect();
    let home: Vec<&str> = home.iter().map(String::as_str).collect();
    let dimensions: Vec<DimensionDetail> = view
        .dimensions
        .iter()
        .map(|reference| dimension_detail(project, reference, &home))
        .collect();
    let metrics: Vec<MetricSummary> = metrics.into_iter().map(metric_summary).collect();
    Detail::View {
        name: view.name.clone(),
        description: view.description.clone(),
        metrics,
        dimensions,
        default_filters: view.default_filters.clone(),
        rls: view.rls.clone(),
    }
}

fn dimension_detail(project: &SemanticProject, reference: &str, home: &[&str]) -> DimensionDetail {
    let unknown: DimensionDetail = DimensionDetail {
        name: reference.to_owned(),
        model: None,
        kind: "unknown".to_owned(),
        description: None,
    };
    match resolve_dimension(project, reference, home) {
        Ok(DimensionTarget::Model { model, name, .. }) => {
            let dimension: Option<&Dimension> = project
                .semantic_models
                .iter()
                .find(|candidate| candidate.name == model)
                .and_then(|found: &SemanticModel| find_dimension(found, &name));
            DimensionDetail {
                model: Some(model),
                kind: dimension.map_or_else(|| "entity".to_owned(), dimension_kind),
                description: dimension.and_then(|dimension| dimension.description.clone()),
                ..unknown
            }
        }
        Ok(DimensionTarget::MetricTime { .. }) => DimensionDetail {
            kind: "time".to_owned(),
            ..unknown
        },
        Err(_) => unknown,
    }
}

fn find_dimension<'model>(model: &'model SemanticModel, name: &str) -> Option<&'model Dimension> {
    model
        .dimensions
        .iter()
        .find(|dimension| dimension.name == name)
}
