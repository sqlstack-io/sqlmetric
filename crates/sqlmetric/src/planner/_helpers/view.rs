//! The query the planner answers: a semantic view's metrics and dimensions by default, only those, and its default filters; composite-key entities as one group-by per key part, such as `order_line__order_id`; and whether a view's export can be written.

use crate::context::errors::ContextError;
use crate::context::main::bind_context::bind_context;
use crate::context::types::QueryContext;
use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{Entity, Export, Metric, Origin, SemanticProject, SemanticView};
use crate::ir::types::{Granularity, Materialization};
use crate::planner::_helpers::rows::quoted;
use crate::planner::_helpers::shape::distinct;
use crate::planner::models::{MetricQuery, PlannedExport, PlannedQuery};
use crate::planner::types::Planning;
use crate::resolve::main::metric_models::metric_models;
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::resolve::models::DimensionTarget;

/// The query the planner answers: `query` through its view, with each composite-key entity group-by split into its key parts.
pub(crate) fn viewed_query(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<MetricQuery, Vec<Diagnostic>> {
    expanded_keys(project, &view_applied(project, query)?)
}

/// `query` as its view answers it, with the view's default filters and rls rules ahead of its own filters and, when it names neither, its metrics and dimensions.
fn view_applied(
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
    let mut filters: Vec<String> = view_conditions(view, &query.context)?;
    filters.extend(query.filters.iter().cloned());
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
    let home: Vec<String> = home_models(project, &view.metrics);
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

/// The models `metrics` read, each once, so a dimension on one of them is not taken for an ambiguous one.
fn home_models(project: &SemanticProject, metrics: &[String]) -> Vec<String> {
    let mut models: Vec<String> = Vec::new();
    for model in metrics
        .iter()
        .filter_map(|reference| resolve_metric(project, reference, None))
        .flat_map(|metric| metric_models(project, metric))
    {
        if !models.contains(&model) {
            models.push(model);
        }
    }
    models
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

/// The view's export, or why it has none an export can write: an export has no caller, so it cannot apply rules or default filters that read the caller context.
fn exported(view: &SemanticView) -> Result<&Export, Vec<Diagnostic>> {
    let callerless: QueryContext = QueryContext::new();
    let per_caller: bool = !view.rls.is_empty()
        || view
            .default_filters
            .iter()
            .any(|filter| bind_context(filter, &callerless).is_err());
    let problem: String = match &view.export {
        None => format!(
            "view \"{}\" declares no export; add export = {{ materialized = \"table\", schema = \"...\" }}",
            view.name
        ),
        Some(_) if per_caller => format!(
            "view \"{}\" filters rows per caller with rls or @@CTX, which an exported relation cannot; \
             export a view that reads no caller context, and grant access to its relation in the warehouse",
            view.name
        ),
        Some(export) => return Ok(export),
    };
    Err(vec![refusal(view, problem)])
}

/// An SM016 error at the view.
fn refusal(view: &SemanticView, message: String) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidExport, message, Some(&view.origin))
}

/// The project relation, a model's or the time spine's, that writing `table` in `schema` would replace, compared without quotes or case; with no schema, any relation of that name.
fn overwritten(project: &SemanticProject, schema: Option<&str>, table: &str) -> Option<String> {
    let wanted_schema: Option<String> = schema.map(str::to_ascii_lowercase);
    let wanted_table: String = table.to_ascii_lowercase();
    project
        .semantic_models
        .iter()
        .map(|model| model.relation.as_str())
        .chain(
            project
                .time_spine
                .iter()
                .map(|spine| spine.relation.as_str()),
        )
        .find(|relation| {
            let parts: Vec<String> = relation_parts(relation);
            let Some((name, rest)) = parts.split_last() else {
                return false;
            };
            *name == wanted_table
                && match (&wanted_schema, rest.last()) {
                    (Some(schema), Some(declared)) => schema == declared,
                    _ => true,
                }
        })
        .map(str::to_owned)
}

/// `relation`'s dot-separated parts, unquoted and lowercased.
fn relation_parts(relation: &str) -> Vec<String> {
    relation
        .split('.')
        .map(|part| part.trim().trim_matches('"').to_ascii_lowercase())
        .collect()
}

/// `query` with each group-by of a composite-key entity replaced by one group-by per key part, in key order, or why one cannot be.
fn expanded_keys(
    project: &SemanticProject,
    query: &MetricQuery,
) -> Result<MetricQuery, Vec<Diagnostic>> {
    let models: Vec<String> = home_models(project, &query.metrics);
    let home: Vec<&str> = models.iter().map(String::as_str).collect();
    let mut group_by: Vec<String> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for reference in &query.group_by {
        match (
            composite_entity(project, reference, &home),
            home.iter()
                .find_map(|model| key_part(project, reference, &[model])),
        ) {
            (Some(entity), _) if entity.key.iter().all(|part| is_identifier(part)) => group_by
                .extend(
                    entity
                        .key
                        .iter()
                        .map(|part| format!("{reference}__{part}")),
                ),
            (Some(entity), _) => diagnostics.push(Diagnostic::error(
                DiagnosticCode::Unsupported,
                format!(
                    "\"{reference}\" groups by an entity whose composite key [{}] has a part that is not a column",
                    entity.key.join(", ")
                ),
                None,
            )),
            (None, Some((entity_reference, _)))
                if resolve_dimension(project, reference, &home).is_err() =>
            {
                diagnostics.push(Diagnostic::error(
                DiagnosticCode::Unsupported,
                format!(
                    "\"{reference}\" groups by one part of entity \"{entity_reference}\"'s composite key \
                     [{}]; group by \"{entity_reference}\" for every part",
                    home.iter()
                        .find_map(|model| composite_entity(project, &entity_reference, &[model]))
                        .map(|entity| entity.key.join(", "))
                        .unwrap_or_default()
                ),
                None,
            ));
            }
            (None, _) => group_by.push(reference.clone()),
        }
    }
    if !diagnostics.is_empty() {
        return Err(diagnostics);
    }
    Ok(MetricQuery {
        group_by,
        ..query.clone()
    })
}

/// The entity reference and key position a group-by such as `order_line__order_id` reads, when its prefix names a composite-key entity and its last part one of that key's columns.
pub(crate) fn key_part(
    project: &SemanticProject,
    reference: &str,
    home: &[&str],
) -> Option<(String, usize)> {
    let (entity_reference, part) = reference.rsplit_once("__")?;
    let entity: &Entity = composite_entity(project, entity_reference, home)?;
    let position: usize = entity.key.iter().position(|key| key == part)?;
    Some((entity_reference.to_owned(), position))
}

/// The entity `reference` names, read from the `home` models, when its key has more than one part.
fn composite_entity<'project>(
    project: &'project SemanticProject,
    reference: &str,
    home: &[&str],
) -> Option<&'project Entity> {
    let Ok(DimensionTarget::Model { model, name, .. }) =
        resolve_dimension(project, reference, home)
    else {
        return None;
    };
    project
        .semantic_models
        .iter()
        .find(|candidate| candidate.name == model)?
        .entities
        .iter()
        .find(|entity| entity.name == name && entity.key.len() > 1)
}

/// Whether `text` is a plain column name.
pub(crate) fn is_identifier(text: &str) -> bool {
    let mut characters = text.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

impl Planning {
    /// Plan an export using the selected source type checks.
    pub fn plan_export(
        self,
        project: &SemanticProject,
        name: &str,
    ) -> Result<PlannedExport, Vec<Diagnostic>> {
        let Some(view) = project.views.iter().find(|view| view.name == name) else {
            return Err(vec![Diagnostic::error(
                DiagnosticCode::UnknownReference,
                format!("the export names view \"{name}\", which is not defined"),
                None,
            )]);
        };
        let export: &Export = exported(view)?;
        let table: &str = export.name.as_deref().unwrap_or(&view.name);
        if let Some(relation) = overwritten(project, export.schema.as_deref(), table) {
            return Err(vec![refusal(
                view,
                format!(
                    "view \"{}\" exports to \"{table}\", which would replace relation {relation} the project reads; export it under another schema or name",
                    view.name
                ),
            )]);
        }
        let query: PlannedQuery = self.plan_query(
            project,
            &MetricQuery {
                view: Some(view.name.clone()),
                ..MetricQuery::default()
            },
        )?;
        let kind: &str = match export.materialized {
            Materialization::Table => "TABLE",
            Materialization::View => "VIEW",
        };
        let (relation, mut statements) = match &export.schema {
            Some(schema) => (
                format!("{}.{}", quoted(schema), quoted(table)),
                vec![format!("CREATE SCHEMA IF NOT EXISTS {}", quoted(schema))],
            ),
            None => (quoted(table), Vec::new()),
        };
        statements.push(format!(
            "CREATE OR REPLACE {kind} {relation} AS\n{}",
            query.sql
        ));
        Ok(PlannedExport {
            view: view.name.clone(),
            statements,
            relation,
            materialized: export.materialized,
            query,
        })
    }
}
