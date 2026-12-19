//! The shop project, for the lowering tests.

use std::path::{Path, PathBuf};

use sqlmetric::ir::models::{Metric, SemanticProject};

/// The shop project's root.
pub(crate) fn shop_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop")
}

/// The shop project, which loads without diagnostics.
pub(crate) fn shop() -> SemanticProject {
    let loaded = sqlmetric::load_project(&shop_root()).expect("the shop project loads");
    assert_eq!(loaded.diagnostics, Vec::new());
    loaded.project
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

/// Owned copies of `names`.
pub(crate) fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}
