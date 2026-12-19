//! A query of a semantic view: the view's metrics and dimensions by default, only those, and its default filters.

use crate::context::errors::ContextError;
use crate::context::main::bind_context::bind_context;
use crate::context::types::QueryContext;
use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Metric, Origin, SemanticProject, SemanticView};
use crate::ir::types::Granularity;
use crate::planner::_helpers::shape::distinct;
use crate::planner::models::MetricQuery;
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::resolve::models::DimensionTarget;

/// `query` as its view answers it, with the view's default filters and, when it names neither, its metrics and dimensions.
pub(crate) fn viewed_query(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<MetricQuery, Vec<Diagnostic>> {
    let Some(name) = query.view.as_deref() else {
        return Ok(query.clone());
    };
    let Some(view) = project.views.iter().find(|view| view.name == name) else {
        return Err(vec![Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("the query names view \"{name}\", which is not defined"),
            None,
        )]);
    };
    let whole: bool = query.metrics.is_empty() && query.group_by.is_empty();
    let metrics: Vec<String> = if whole {
        view.metrics.clone()
    } else {
        query.metrics.clone()
    };
    let group_by: Vec<String> = if whole {
        view.dimensions.clone()
    } else {
        query.group_by.clone()
    };
    let diagnostics: Vec<Diagnostic> = unoffered(project, view, (&metrics, &group_by));
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    let mut filters: Vec<String> = query.filters.clone();
    filters.extend(view_conditions(view, &query.context)?);
    Ok(MetricQuery {
        metrics,
        group_by,
        filters,
        ..query.clone()
    })
}

/// The view's default filters and rls rules with the caller context bound into them, or an error naming each value it lacks; a query's own filters never read the context.
fn view_conditions(
    view: &SemanticView,
    context: &QueryContext,
) -> Result<Vec<String>, Vec<Diagnostic>> {
    let reader: String = format!("view \"{}\"", view.name);
    let (filters, errors): (Vec<_>, Vec<_>) = view
        .default_filters
        .iter()
        .chain(&view.rls)
        .map(|condition| bind_context(condition, context))
        .partition(Result::is_ok);
    if !errors.is_empty() {
        let origin: Option<&Origin> = Some(&view.origin);
        return Err(distinct(
            errors
                .into_iter()
                .filter_map(Result::err)
                .map(|error| match error {
                    ContextError::Missing(key) => Diagnostic::error(
                        DiagnosticCode::MissingContext,
                        format!("{reader} reads \"{key}\" from the caller context, which does not hold it"),
                        origin,
                    ),
                    ContextError::Invalid(message) => {
                        Diagnostic::error(DiagnosticCode::InvalidExpression, message, origin)
                    }
                })
                .collect(),
        ));
    }
    Ok(filters.into_iter().filter_map(Result::ok).collect())
}

/// An error for each metric and group-by the view does not offer.
fn unoffered(
    project: &SemanticProject,
    view: &SemanticView,
    (metrics, group_by): (&[String], &[String]),
) -> Vec<Diagnostic> {
    let home: Vec<String> = view
        .metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .flat_map(|metric| metric_models(project, metric))
        .collect();
    let home: Vec<&str> = home.iter().map(String::as_str).collect();
    let metric_errors = metrics
        .iter()
        .filter(|reference| !offers_metric(project, view, reference))
        .map(|reference| not_offered(view, "metric", reference, &view.metrics));
    let dimension_errors = group_by
        .iter()
        .filter(|reference| !offers_dimension(project, view, reference, &home))
        .map(|reference| not_offered(view, "dimension", reference, &view.dimensions));
    distinct(metric_errors.chain(dimension_errors).collect())
}

/// Whether `reference` names one of the view's metrics, or names no metric at all, which the planner reports.
fn offers_metric(project: &SemanticProject, view: &SemanticView, reference: &str) -> bool {
    let Some(asked) = resolve_metric(project, reference, None) else {
        return true;
    };
    view.metrics
        .iter()
        .filter_map(|offered| resolve_metric(project, offered, None))
        .any(|offered: &Metric| std::ptr::eq(offered, asked))
}

/// Whether `reference` reads a view dimension at its granularity or a coarser one, or names none, which the planner reports.
fn offers_dimension(
    project: &SemanticProject,
    view: &SemanticView,
    reference: &str,
    home: &[&str],
) -> bool {
    let Ok(asked) = resolve_dimension(project, reference, home) else {
        return true;
    };
    view.dimensions
        .iter()
        .flat_map(|offered| resolve_dimension(project, offered, home))
        .any(|offered| same_dimension(&offered, &asked))
}

/// Whether `asked` reads the dimension `offered` names, through the same entities when both name them.
fn same_dimension(offered: &DimensionTarget, asked: &DimensionTarget) -> bool {
    match (offered, asked) {
        (
            DimensionTarget::MetricTime { granularity: grain },
            DimensionTarget::MetricTime { granularity: read },
        ) => coarse_enough(*grain, *read),
        (
            DimensionTarget::Model {
                model,
                name,
                entity_path,
                granularity: grain,
            },
            DimensionTarget::Model {
                model: asked_model,
                name: asked_name,
                entity_path: asked_path,
                granularity: read,
            },
        ) => {
            model == asked_model
                && name == asked_name
                && (entity_path == asked_path || entity_path.is_empty() || asked_path.is_empty())
                && coarse_enough(*grain, *read)
        }
        _ => false,
    }
}

/// Whether a dimension offered at `grain` can be read at `read`: any granularity when the view names none, else the same or a coarser one.
fn coarse_enough(grain: Option<Granularity>, read: Option<Granularity>) -> bool {
    match (grain, read) {
        (None, _) => true,
        (Some(grain), Some(read)) => read >= grain,
        (Some(_), None) => false,
    }
}

/// The error for a `kind` the view does not offer, listing what it does.
fn not_offered(view: &SemanticView, kind: &str, reference: &str, offered: &[String]) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::UnknownReference,
        format!(
            "view \"{}\" does not offer {kind} \"{reference}\"; it offers {}",
            view.name,
            offered.join(", ")
        ),
        Some(&view.origin),
    )
}
