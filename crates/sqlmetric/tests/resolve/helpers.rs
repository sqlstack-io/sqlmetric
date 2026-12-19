//! The shop project, for the resolution tests.

use std::path::{Path, PathBuf};

use sqlmetric::ir::models::SemanticProject;
use sqlmetric::ir::types::Granularity;
use sqlmetric::resolve::models::DimensionTarget;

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

/// The target naming dimension `name` of `model`, reached through the entities in `path`.
pub(crate) fn model(
    model: &str,
    name: &str,
    path: &[&str],
    granularity: Option<Granularity>,
) -> Option<DimensionTarget> {
    Some(DimensionTarget::Model {
        model: model.to_owned(),
        name: name.to_owned(),
        entity_path: path.iter().map(|entity| (*entity).to_owned()).collect(),
        granularity,
    })
}
