//! Reading a manifest in whichever format wrote it.

use std::path::Path;

use sqlmetric::project::errors::LoadError;
use sqlmetric::project::models::LoadedProject;

use crate::cli::models::SourceArgs;

/// The field naming the version of SQLBuild's `semantic.json`.
const SQLBUILD_VERSION_FIELD: &str = "semantic_version";

/// The field every MetricFlow `semantic_manifest.json` has.
const METRICFLOW_MODELS_FIELD: &str = "semantic_models";

/// The project in the manifest at `path`: SQLBuild's `semantic.json` when it names a `semantic_version` and no `semantic_models`, otherwise MetricFlow's `semantic_manifest.json`.
fn read_manifest(path: &Path) -> Result<LoadedProject, LoadError> {
    let text: String = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    let from_sqlbuild: bool = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(value) => {
            value.get(SQLBUILD_VERSION_FIELD).is_some()
                && value.get(METRICFLOW_MODELS_FIELD).is_none()
        }
        Err(_) => false,
    };
    match from_sqlbuild {
        true => sqlmetric::load_sqlbuild(path),
        false => sqlmetric::load_manifest(path),
    }
}

/// The project `source` names: the manifest it names, else the project directory.
pub(crate) fn read_source(source: &SourceArgs) -> Result<LoadedProject, LoadError> {
    match &source.manifest {
        Some(manifest) => read_manifest(manifest),
        None => sqlmetric::load_project(&source.project_dir),
    }
}
