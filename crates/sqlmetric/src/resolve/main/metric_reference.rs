//! `metric_reference`: the entity and metric a filter's `<entity>__<metric>` reference names.

use crate::ir::models::SemanticProject;
use crate::resolve::main::resolve_metric::resolve_metric;

/// The entity and metric `reference` names as `<entity>__<metric>`, such as `customer__orders.order_count`, when the part after its first `__` is a metric.
pub(crate) fn metric_reference<'reference>(
    project: &SemanticProject,
    reference: &'reference str,
) -> Option<(&'reference str, &'reference str)> {
    let (entity, metric) = reference.split_once("__")?;
    resolve_metric(project, metric, None).map(|_| (entity, metric))
}
