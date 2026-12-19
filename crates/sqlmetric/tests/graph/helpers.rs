//! The shop project, for the join graph tests.

use std::path::{Path, PathBuf};

use sqlmetric::ir::models::SemanticProject;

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
