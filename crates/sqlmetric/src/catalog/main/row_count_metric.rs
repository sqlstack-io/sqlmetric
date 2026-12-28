//! `row_count_metric`: the metric a view's `COUNT(*)` reads.

use crate::catalog::_helpers::row_counts::{counts_rows, suggestion};
use crate::ir::models::{SemanticProject, SemanticView};
use crate::resolve::main::resolve_metric::resolve_metric;

/// The metric of `view` that counts its rows, as the view lists it, such as `orders.order_count`. This is its one metric that counts its own model's rows: a count or distinct count of that model's primary key, a sum of `1` or a count of a constant, with no time shift, grain change or time spine fill. `COUNT(*)` reads it without its own filters, so it counts every row the view keeps under its default filters and rls rules. Otherwise, the refusal says what to add, or names each candidate's `SUM` when there are several.
pub fn row_count_metric(project: &SemanticProject, view: &SemanticView) -> Result<String, String> {
    let candidates: Vec<&String> = view
        .metrics
        .iter()
        .filter(|reference| {
            resolve_metric(project, reference, None)
                .is_some_and(|metric| counts_rows(project, metric))
        })
        .collect();
    match candidates.as_slice() {
        [only] => Ok((*only).clone()),
        [] => Err(format!(
            "semantic view \"{}\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view {}",
            view.name,
            suggestion(project, view)
        )),
        several => Err(format!(
            "semantic view \"{}\" has several metrics that count rows, so COUNT(*) is ambiguous; select one of {}",
            view.name,
            several
                .iter()
                .map(|reference| format!("SUM(\"{reference}\")"))
                .collect::<Vec<String>>()
                .join(", ")
        )),
    }
}
