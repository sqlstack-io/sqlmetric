//! MetricFlow manifests: the shop project's, and those generated from MetricFlow's own fixtures.

use std::path::{Path, PathBuf};

use sqlmetric::diagnostics::types::{DiagnosticCode, Severity};
use sqlmetric::ir::models::{Metric, MetricDefinition, SemanticProject, StageModifiers};
use sqlmetric::ir::types::TimeShift;
use sqlmetric::project::models::LoadedProject;

/// The shop project's manifest, which dbt parse wrote, under `tests`.
const SHOP_MANIFEST: &str = "projects/shop_metricflow/semantic_manifest.json";

/// The repository's `tests` directory.
pub(crate) fn tests_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests")
}

/// The manifest at `path` under `tests`, read and validated.
pub(crate) fn manifest(path: &str) -> LoadedProject {
    sqlmetric::load_manifest(&tests_root().join(path)).expect("the manifest loads")
}

/// The shop project's manifest, which dbt parse wrote.
pub(crate) fn shop() -> SemanticProject {
    manifest(SHOP_MANIFEST).project
}

/// The metric `name` of `model`, or of the project with none.
pub(crate) fn metric<'project>(
    project: &'project SemanticProject,
    model: Option<&str>,
    name: &str,
) -> &'project Metric {
    project
        .metrics
        .iter()
        .find(|metric| metric.name == name && metric.model.as_deref() == model)
        .unwrap_or_else(|| panic!("metric {model:?}.{name} exists"))
}

/// The number of errors and of warnings that reading and validating `loaded` reports.
pub(crate) fn severity_counts(loaded: &LoadedProject) -> (usize, usize) {
    let diagnostics = sqlmetric::project_diagnostics(loaded);
    let errors: usize = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    (errors, diagnostics.len() - errors)
}

/// Owned copies of `names`.
pub(crate) fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// A directory holding the shop manifest with each `from` of `edits` replaced by its `to`, in order, where each `from` occurs once.
pub(crate) fn edited_manifest(edits: &[(&str, &str)]) -> tempfile::TempDir {
    let text = edits.iter().fold(
        std::fs::read_to_string(tests_root().join(SHOP_MANIFEST)).expect("read the shop manifest"),
        |text, (from, to)| {
            assert_eq!(
                text.matches(from).count(),
                1,
                "the shop manifest contains {:?} exactly once",
                from
            );
            text.replacen(from, to, 1)
        },
    );
    let directory = tempfile::tempdir().expect("temporary directory");
    std::fs::write(directory.path().join("semantic_manifest.json"), text)
        .expect("write the manifest");
    directory
}

/// The code, severity and message of each diagnostic the manifest in `directory` reports.
pub(crate) fn diagnostics(directory: &Path) -> Vec<(DiagnosticCode, Severity, String)> {
    let loaded = sqlmetric::load_manifest(&directory.join("semantic_manifest.json"))
        .expect("the manifest loads");
    sqlmetric::project_diagnostics(&loaded)
        .into_iter()
        .map(|diagnostic| (diagnostic.code, diagnostic.severity, diagnostic.message))
        .collect()
}

/// The project the manifest in `directory` lowers to.
pub(crate) fn edited_project(directory: &Path) -> SemanticProject {
    sqlmetric::load_manifest(&directory.join("semantic_manifest.json"))
        .expect("the manifest loads")
        .project
}

/// The code and message of each of `found`'s errors.
pub(crate) fn errors_of(
    found: &[(DiagnosticCode, Severity, String)],
) -> Vec<(DiagnosticCode, String)> {
    found
        .iter()
        .filter(|(_, severity, _)| *severity == Severity::Error)
        .map(|(code, _, message)| (*code, message.clone()))
        .collect()
}

/// The fragments no warning in `found` contains.
pub(crate) fn missing_warnings<'fragment>(
    found: &[(DiagnosticCode, Severity, String)],
    fragments: &[&'fragment str],
) -> Vec<&'fragment str> {
    fragments
        .iter()
        .copied()
        .filter(|fragment| !has_warning(found, fragment))
        .collect()
}

fn has_warning(found: &[(DiagnosticCode, Severity, String)], fragment: &str) -> bool {
    found
        .iter()
        .any(|(_, severity, message)| *severity == Severity::Warning && message.contains(fragment))
}

/// A stage metric reading `metric`.
pub(crate) fn stage(metric: &str) -> MetricDefinition {
    MetricDefinition::Stage {
        metric: metric.to_owned(),
    }
}

/// Stage modifiers that only shift time.
pub(crate) fn shifted(time_shift: TimeShift) -> StageModifiers {
    StageModifiers {
        time_shift: Some(time_shift),
        ..StageModifiers::default()
    }
}
