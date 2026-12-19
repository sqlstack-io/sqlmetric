//! Semantic view checks: every metric and dimension exists and every dimension joins one way.

use crate::context::main::context_free::context_free;
use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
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
    let rule_what: String = format!("{what} rls rule");
    let conditions = view
        .default_filters
        .iter()
        .map(|filter| (filter, &filter_what))
        .chain(view.rls.iter().map(|rule| (rule, &rule_what)));
    for (condition, condition_what) in conditions {
        let filter_site: ReadSite<'_> = ReadSite {
            what: condition_what,
            ..dimension_site
        };
        match context_free(condition) {
            Ok(free) if condition_what == &rule_what && reads_nothing(&free) => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::InvalidExpression,
                    format!("{rule_what} \"{condition}\" reads no dimension, so it does not restrict rows"),
                    Some(&view.origin),
                ));
            }
            Ok(free) => diagnostics.extend(filter_diagnostics(project, &free, None, filter_site)),
            Err(error) => diagnostics.push(Diagnostic::error(
                DiagnosticCode::InvalidExpression,
                format!("{condition_what} {error}"),
                Some(&view.origin),
            )),
        }
    }
    diagnostics
}

/// Whether `condition` parses and names no dimension or column, such as `@@CTX:allowed` or `TRUE`.
fn reads_nothing(condition: &str) -> bool {
    expression_references(condition).is_ok_and(|references| references.is_empty())
}
