//! Semantic view checks: every metric and dimension exists and every dimension joins one way.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Metric, SemanticProject, SemanticView};
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::validation::_helpers::reachability::{dimension_diagnostics, filter_diagnostics};
use crate::validation::_helpers::timing::untimed_metrics;
use crate::validation::models::ReadSite;

/// Each view's unknown metrics, and dimensions or filters its metrics cannot reach.
pub(crate) fn view_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    project
        .views
        .iter()
        .flat_map(|view| one_view_diagnostics(project, view))
        .collect()
}

fn one_view_diagnostics(project: &SemanticProject, view: &SemanticView) -> Vec<Diagnostic> {
    let what: String = format!("view \"{}\"", view.name);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let mut home: Vec<String> = Vec::new();
    for reference in &view.metrics {
        let Some(metric) = resolve_metric(project, reference, None) else {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::UnknownReference,
                format!(
                    "{what} lists metric \"{reference}\", which does not exist; qualify a model's \
                     metric as <model>.<metric>"
                ),
                Some(&view.origin),
            ));
            continue;
        };
        for model in metric_models(project, metric) {
            if !home.contains(&model) {
                home.push(model);
            }
        }
    }
    if view.metrics.is_empty() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("{what} lists no metrics"),
            Some(&view.origin),
        ));
    }
    let dimension_what: String = format!("{what} dimension");
    let read: Vec<&Metric> = view
        .metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .collect();
    let untimed: Vec<String> = untimed_metrics(project, &read);
    let dimension_site: ReadSite<'_> = ReadSite {
        what: &dimension_what,
        home: &home,
        untimed: &untimed,
        origin: &view.origin,
    };
    for dimension in &view.dimensions {
        diagnostics.extend(dimension_diagnostics(project, dimension, dimension_site));
    }
    let filter_what: String = format!("{what} default filter");
    for filter in &view.default_filters {
        let filter_site: ReadSite<'_> = ReadSite {
            what: &filter_what,
            ..dimension_site
        };
        diagnostics.extend(filter_diagnostics(project, filter, None, filter_site));
    }
    diagnostics
}
