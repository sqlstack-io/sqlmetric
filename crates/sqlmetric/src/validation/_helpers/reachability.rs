//! Dimensions read from metrics of other models, which need exactly one join path.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::expression_references::expression_references;
use crate::expressions::models::Reference;
use crate::graph::main::follow_entity_path::follow_entity_path;
use crate::graph::main::join_paths::join_paths;
use crate::graph::main::version_join_hint::version_join_hint;
use crate::graph::models::JoinPath;
use crate::ir::main::granularity_name::granularity_name;
use crate::ir::models::{SemanticModel, SemanticProject};
use crate::ir::types::Granularity;
use crate::resolve::main::metric_reference::metric_reference;
use crate::resolve::main::resolve_dimension::resolve_dimension;
use crate::resolve::models::DimensionTarget;
use crate::validation::_helpers::columns::reads_declared_column;
use crate::validation::models::ReadSite;

/// Problems with `reference`: it names no dimension, or a home model cannot reach it one way.
pub(crate) fn dimension_diagnostics(
    project: &SemanticProject,
    reference: &str,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let home: Vec<&str> = site.home.iter().map(String::as_str).collect();
    match resolve_dimension(project, reference, &home) {
        Ok(target) => reachability_diagnostics(project, (reference, &target), site),
        Err(message) => vec![Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("{}: {message}", site.what),
            Some(site.origin),
        )],
    }
}

/// Problems with `filter`: invalid SQL, or a name that is no reachable dimension or `columns_of` column.
pub(crate) fn filter_diagnostics(
    project: &SemanticProject,
    filter: &str,
    columns_of: Option<&SemanticModel>,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let references: Vec<Reference> = match expression_references(filter) {
        Ok(references) => references,
        Err(error) => {
            return vec![Diagnostic::error(
                DiagnosticCode::InvalidExpression,
                format!("{} \"{filter}\" is not valid SQL: {error}", site.what),
                Some(site.origin),
            )];
        }
    };
    let home: Vec<&str> = site.home.iter().map(String::as_str).collect();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for reference in references {
        let dotted: String = reference.dotted();
        match resolve_dimension(project, &dotted, &home) {
            Ok(_) if metric_reference(project, &dotted).is_some() => {
                diagnostics.push(Diagnostic::error(
                    DiagnosticCode::DuplicateName,
                    format!(
                        "{} \"{filter}\": \"{dotted}\" names both a dimension and a metric per entity; rename one of them",
                        site.what
                    ),
                    Some(site.origin),
                ))
            }
            Ok(target) => {
                diagnostics.extend(reachability_diagnostics(project, (&dotted, &target), site))
            }
            Err(message) => match metric_reference(project, &dotted) {
                Some((entity, _)) => diagnostics.extend(dimension_diagnostics(project, entity, site)),
                None if is_model_column(columns_of, &reference) => {}
                None => diagnostics.push(Diagnostic::error(
                    DiagnosticCode::UnknownReference,
                    format!("{} \"{filter}\": {message}", site.what),
                    Some(site.origin),
                )),
            },
        }
    }
    diagnostics
}

fn is_model_column(model: Option<&SemanticModel>, reference: &Reference) -> bool {
    model.is_some_and(|model| {
        let qualified_by_model: bool = match reference.parts.as_slice() {
            [_] => true,
            [qualifier, _] => *qualifier == model.name,
            _ => false,
        };
        qualified_by_model && reads_declared_column(model, reference)
    })
}

fn reachability_diagnostics(
    project: &SemanticProject,
    (reference, target): (&str, &DimensionTarget),
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let (model, entity_path) = match target {
        DimensionTarget::MetricTime { granularity } => {
            return metric_time_diagnostics(project, reference, *granularity, site);
        }
        DimensionTarget::Model {
            model,
            name,
            entity_path,
            granularity,
        } => {
            let declared: Option<Granularity> = project
                .semantic_models
                .iter()
                .filter(|candidate| candidate.name == *model)
                .flat_map(|candidate| &candidate.dimensions)
                .find(|dimension| dimension.name == *name)
                .and_then(|dimension| dimension.time_granularity);
            if let Some(message) = finer_than(
                reference,
                *granularity,
                declared,
                &format!("\"{model}.{name}\""),
            ) {
                return vec![Diagnostic::error(
                    DiagnosticCode::InvalidTime,
                    format!("{}: {message}", site.what),
                    Some(site.origin),
                )];
            }
            (model, entity_path)
        }
    };
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for home in site.home.iter().filter(|home| *home != model) {
        let problem: Option<(DiagnosticCode, String)> = match entity_path.as_slice() {
            [] => path_problem(reference, home, model, &join_paths(project, home, model)),
            path => entity_path_problem(project, reference, (home, model), path),
        };
        if let Some((code, message)) = problem {
            let message: String = match version_join_hint(project, (home, model), entity_path) {
                Some(hint) if code == DiagnosticCode::NoJoinPath => format!("{message}: {hint}"),
                _ => message,
            };
            diagnostics.push(Diagnostic::error(
                code,
                format!("{}: {message}", site.what),
                Some(site.origin),
            ));
        }
    }
    diagnostics
}

/// Problems reading `metric_time`: a granularity finer than the time spine's, or a metric with no time.
fn metric_time_diagnostics(
    project: &SemanticProject,
    reference: &str,
    granularity: Option<Granularity>,
    site: ReadSite<'_>,
) -> Vec<Diagnostic> {
    let spine: Option<Granularity> = project.time_spine.as_ref().map(|spine| spine.granularity);
    let finer: Option<String> = finer_than(reference, granularity, spine, "the time spine");
    let untimed = site.untimed.iter().map(|metric| {
        format!(
            "\"{reference}\" puts metric \"{metric}\" on metric_time, but it has no time_dimension and its model \
             no default_time_dimension"
        )
    });
    finer
        .into_iter()
        .chain(untimed)
        .map(|message| {
            Diagnostic::error(
                DiagnosticCode::InvalidTime,
                format!("{}: {message}", site.what),
                Some(site.origin),
            )
        })
        .collect()
}

/// Why `granularity` is finer than `declared` of `what`, or none when it is not.
fn finer_than(
    reference: &str,
    granularity: Option<Granularity>,
    declared: Option<Granularity>,
    what: &str,
) -> Option<String> {
    let (Some(granularity), Some(declared)) = (granularity, declared) else {
        return None;
    };
    (granularity < declared).then(|| {
        format!(
            "\"{reference}\" asks for {}, but {what} is only as fine as {}",
            granularity_name(granularity),
            granularity_name(declared)
        )
    })
}

/// Why following `path` from `home` does not reach `model`, or none when it does.
fn entity_path_problem(
    project: &SemanticProject,
    reference: &str,
    (home, model): (&str, &str),
    path: &[String],
) -> Option<(DiagnosticCode, String)> {
    let message: String = match follow_entity_path(project, home, path) {
        Ok(reached) if reached.iter().any(|candidate| candidate == model) => return None,
        Ok(reached) => format!(
            "\"{reference}\" follows its entities from model \"{home}\" to {}, not to model \"{model}\"",
            quoted(&reached)
        ),
        Err((0, _)) => format!(
            "\"{reference}\" starts at entity \"{}\", which model \"{home}\" does not join on",
            path.first().map_or("", String::as_str)
        ),
        Err((hop, reached)) => format!(
            "\"{reference}\" joins on entity \"{}\" from {}, which do not join on it",
            path.get(hop).map_or("", String::as_str),
            quoted(&reached)
        ),
    };
    Some((DiagnosticCode::NoJoinPath, message))
}

fn quoted(models: &[String]) -> String {
    let names: Vec<String> = models
        .iter()
        .map(|model| format!("model \"{model}\""))
        .collect();
    names.join(", ")
}

/// Why `paths` from `home` to `model` do not make one join, or none when they do.
fn path_problem(
    reference: &str,
    home: &str,
    model: &str,
    paths: &[JoinPath],
) -> Option<(DiagnosticCode, String)> {
    match paths {
        [_] => None,
        [] => Some((
            DiagnosticCode::NoJoinPath,
            format!("no join path from model \"{home}\" to model \"{model}\" for \"{reference}\""),
        )),
        [first, ..] => {
            let entities: Vec<&str> = first
                .steps
                .iter()
                .map(|step| step.entity.as_str())
                .collect();
            let name: &str = reference.rsplit('.').next().unwrap_or(reference);
            let listed: Vec<String> = paths.iter().map(ToString::to_string).collect();
            Some((
                DiagnosticCode::AmbiguousJoinPath,
                format!(
                    "\"{reference}\" is reachable from model \"{home}\" by {} join paths: {}; name the \
                     path with its entities, such as \"{}__{name}\"",
                    paths.len(),
                    listed.join("; "),
                    entities.join("__"),
                ),
            ))
        }
    }
}
