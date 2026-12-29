//! The MetricFlow shop project, for the planner tests.

use std::path::Path;

use sqlmetric::ir::models::SemanticProject;
use sqlmetric::planner::models::MetricQuery;

/// The shop project read from its MetricFlow manifest.
pub(crate) fn shop() -> SemanticProject {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/projects/shop_metricflow/semantic_manifest.json");
    sqlmetric::load_manifest(&path)
        .expect("the shop manifest loads")
        .project
}

/// A query of `metrics` grouped by `group_by`, read from `start_time` on.
pub(crate) fn query(metrics: &[&str], group_by: &[&str], start_time: Option<&str>) -> MetricQuery {
    let mut query = MetricQuery::new(
        metrics.iter().map(|name| (*name).to_owned()).collect(),
        group_by.iter().map(|name| (*name).to_owned()).collect(),
    );
    query.start_time = start_time.map(str::to_owned);
    query
}

/// `query` with the query filters `filters`.
pub(crate) fn filtered(mut query: MetricQuery, filters: &[&str]) -> MetricQuery {
    query.filters = filters.iter().map(|filter| (*filter).to_owned()).collect();
    query
}
