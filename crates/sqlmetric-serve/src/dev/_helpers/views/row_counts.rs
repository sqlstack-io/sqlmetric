//! The metric a semantic view's `COUNT(*)` reads: the view's rows, after its default filters and rls rules, whatever filters its own metrics add.

use std::sync::Arc;

use sqlmetric::ir::models::{Metric, SemanticProject, SemanticView};
use sqlmetric::resolve::main::resolve_metric::resolve_metric;

/// The name the metric counting a view's rows takes in its model, which no metric a project defines can take, since a metric's name is an identifier.
const ROW_COUNT_METRIC: &str = "count(*)";

/// `project` with `view` also offering the metric its `COUNT(*)` reads, and that metric's reference, such as `orders.count(*)`: a hidden copy, in its model, of the metric `sqlmetric::row_count_metric` picks, without that metric's own filters, so it counts every row the view keeps, as PostgreSQL's `COUNT(*)` over a view counts the rows its `WHERE` keeps; why the view answers no `COUNT(*)` when it has no such metric.
pub(crate) fn counting_project(
    project: &SemanticProject,
    view: &SemanticView,
) -> Result<(Arc<SemanticProject>, String), String> {
    let picked: String = sqlmetric::row_count_metric(project, view)?;
    let metric: &Metric = resolve_metric(project, &picked, None).ok_or_else(|| {
        format!(
            "metric \"{picked}\" of view \"{}\" is not defined",
            view.name
        )
    })?;
    let model: String = metric.model.clone().ok_or_else(|| {
        format!(
            "metric \"{picked}\" of view \"{}\" belongs to no model",
            view.name
        )
    })?;
    let counting: Metric = Metric {
        name: ROW_COUNT_METRIC.to_owned(),
        filters: Vec::new(),
        hidden: true,
        ..metric.clone()
    };
    let reference: String = format!("{model}.{ROW_COUNT_METRIC}");
    let mut extended: SemanticProject = project.clone();
    extended.metrics.push(counting);
    for each in &mut extended.views {
        if each.name == view.name {
            each.metrics.push(reference.clone());
        }
    }
    Ok((Arc::new(extended), reference))
}
