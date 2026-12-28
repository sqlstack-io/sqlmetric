//! The metric a semantic view's `COUNT(*)` reads: the view's rows, after its default filters and rls rules, whatever filters its own metrics add.

use std::sync::Arc;

use sqlmetric::ir::models::{Metric, SemanticProject, SemanticView};
use sqlmetric::resolve::main::resolve_metric::resolve_metric;

use crate::dev::models::RowSource;

/// The name the metric counting a view's rows takes in its model, which no metric a project defines can take, since a metric's name is an identifier.
const ROW_COUNT_METRIC: &str = "count(*)";

/// `project` with `view` also offering the metric its `COUNT(*)` reads, and that metric's reference, such as `orders.count(*)`: a hidden copy, in its model, of the metric `sqlmetric::row_count_metric` picks, without that metric's own filters, so it counts every row the view keeps, as PostgreSQL's `COUNT(*)` over a view counts the rows its `WHERE` keeps; why the view answers no `COUNT(*)` when it has no such metric.
pub(crate) fn counting_project(
    project: &SemanticProject,
    view: &SemanticView,
) -> Result<(Arc<SemanticProject>, String), String> {
    let picked: String = sqlmetric::row_count_metric(project, view)?;
    let (counting, reference) = unfiltered(project, view, &picked)?;
    Ok((Arc::new(counting), reference))
}

/// How `view`'s rows are read one by one: its row grain as `sqlmetric::row_grain` finds it, over `project` with the view also offering the grain's primary entity as a dimension and a hidden copy of the grain's metric counting its rows without that metric's own filters, which keeps a group for every row the view keeps; why not when the view has no single row grain.
pub(crate) fn row_source(
    project: &SemanticProject,
    view: &SemanticView,
) -> Result<RowSource, String> {
    let grain = sqlmetric::row_grain(project, view)?;
    let picked: &str = grain.counted.as_deref().ok_or_else(|| {
        format!(
            "semantic view \"{}\" has no metric that counts its rows, so its rows are not read one by one; add to the view a count of its model's primary key",
            view.name
        )
    })?;
    let (mut extended, counted) = unfiltered(project, view, picked)?;
    for each in &mut extended.views {
        if each.name == view.name {
            each.dimensions.push(grain.entity.clone());
        }
    }
    Ok(RowSource {
        project: Arc::new(extended),
        entity: grain.entity,
        metrics: grain.metrics,
        counted,
    })
}

/// `project` with `view` also offering a hidden copy of its metric `picked`, named `ROW_COUNT_METRIC` in its model, without `picked`'s own filters, and that copy's reference, such as `orders.count(*)`.
fn unfiltered(
    project: &SemanticProject,
    view: &SemanticView,
    picked: &str,
) -> Result<(SemanticProject, String), String> {
    let metric: &Metric = resolve_metric(project, picked, None).ok_or_else(|| {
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
        time_granularity: None,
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
    Ok((extended, reference))
}
