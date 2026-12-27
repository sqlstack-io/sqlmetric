//! The shop project, for the resolution tests.

use std::path::{Path, PathBuf};

use sqlmetric::ir::models::{AggregateMetric, Metric, MetricDefinition, SemanticProject};
use sqlmetric::ir::types::Granularity;
use sqlmetric::resolve::models::DimensionTarget;

use crate::test_types::AddedMetric;

/// The shop project's root.
pub(crate) fn shop_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop")
}

/// The shop project, which loads without diagnostics.
pub(crate) fn shop() -> SemanticProject {
    let loaded = sqlmetric::load_project(&shop_root()).expect("the shop project loads");
    assert_eq!(loaded.diagnostics, Vec::new());
    loaded.project
}

/// The target naming dimension `name` of `model`, reached through the entities in `path`.
pub(crate) fn model(
    model: &str,
    name: &str,
    path: &[&str],
    granularity: Option<Granularity>,
) -> Option<DimensionTarget> {
    Some(DimensionTarget::Model {
        model: model.to_owned(),
        name: name.to_owned(),
        entity_path: path.iter().map(|entity| (*entity).to_owned()).collect(),
        granularity,
    })
}

/// The shop project with `added` declared on its model and listed by `view`.
pub(crate) fn with_metric(view: &str, added: &AddedMetric) -> SemanticProject {
    let mut project: SemanticProject = shop();
    let mut metric: Metric = project
        .metrics
        .iter()
        .find(|metric| metric.name == "order_count")
        .expect("orders.order_count")
        .clone();
    metric.name = added.name.to_owned();
    metric.model = Some(added.model.to_owned());
    metric.filters = Vec::new();
    metric.definition = MetricDefinition::Aggregate(AggregateMetric {
        agg: added.agg,
        expr: added.expr.to_owned(),
        time_dimension: None,
        non_additive: None,
    });
    project.metrics.push(metric);
    project
        .views
        .iter_mut()
        .filter(|each| each.name == view)
        .for_each(|each| each.metrics.push(format!("{}.{}", added.model, added.name)));
    project
}
