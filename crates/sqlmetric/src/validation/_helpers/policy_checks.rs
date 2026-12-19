//! Row policy checks.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::{RowPolicy, SemanticModel, SemanticProject};
use crate::validation::_helpers::placeholders::without_user_placeholders;
use crate::validation::_helpers::reachability::filter_diagnostics;
use crate::validation::models::ReadSite;

/// Policies on unknown models, and filters their models cannot evaluate.
pub(crate) fn row_policy_diagnostics(project: &SemanticProject) -> Vec<Diagnostic> {
    project
        .row_policies
        .iter()
        .flat_map(|policy| one_policy_diagnostics(project, policy))
        .collect()
}

fn one_policy_diagnostics(project: &SemanticProject, policy: &RowPolicy) -> Vec<Diagnostic> {
    let what: String = format!("row policy \"{}\"", policy.name);
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    if policy.models.is_empty() {
        diagnostics.push(Diagnostic::error(
            DiagnosticCode::UnknownReference,
            format!("{what} restricts no models"),
            Some(&policy.origin),
        ));
    }
    let filter: String = without_user_placeholders(&policy.filter);
    let filter_what: String = format!("{what} filter");
    for name in &policy.models {
        let Some(model) = project
            .semantic_models
            .iter()
            .find(|model| model.name == *name)
        else {
            diagnostics.push(Diagnostic::error(
                DiagnosticCode::UnknownReference,
                format!("{what} restricts model \"{name}\", which does not exist"),
                Some(&policy.origin),
            ));
            continue;
        };
        diagnostics.extend(policy_filter_diagnostics(
            project,
            model,
            &filter,
            (&filter_what, policy),
        ));
    }
    diagnostics
}

fn policy_filter_diagnostics(
    project: &SemanticProject,
    model: &SemanticModel,
    filter: &str,
    (what, policy): (&str, &RowPolicy),
) -> Vec<Diagnostic> {
    let home: [String; 1] = [model.name.clone()];
    let site: ReadSite<'_> = ReadSite {
        what,
        home: &home,
        untimed: &[],
        origin: &policy.origin,
    };
    filter_diagnostics(project, filter, Some(model), site)
}
