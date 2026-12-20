//! `read_sqlbuild`: reads the text of SQLBuild's compiled `semantic.json` into the IR.

use std::path::Path;

use crate::ir::types::ProjectFormat;
use crate::native::main::lower_project::lower_project;
use crate::native::models::SemanticFile;
use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;
use crate::sqlbuild::constants::{SEMANTIC_VERSION, TIME_SPINE_ITEM, VERSION_FIELD};
use crate::sqlbuild::models::{CompiledSemantics, SemanticDocument};

/// Reads `text`, SQLBuild's compiled semantics, as the `semantic.json` at `path`, which diagnostics name; for a caller that holds the semantics in memory, such as SQLBuild itself. Each document lowers as the semantic file it names would.
pub fn read_sqlbuild(text: &str, path: &Path) -> Result<LoadedProject, LoadError> {
    let parse_error = |message: String| LoadError::Parse {
        path: path.to_path_buf(),
        message,
    };
    let value: serde_json::Value =
        serde_json::from_str(text).map_err(|error| parse_error(error.to_string()))?;
    match value.get(VERSION_FIELD) {
        Some(version) if version.as_u64() == Some(SEMANTIC_VERSION) => {}
        Some(version) => {
            return Err(parse_error(format!(
                "{VERSION_FIELD} {version} is not one this release reads; it reads \
                 {SEMANTIC_VERSION}, so upgrade sqlmetric or compile with a matching SQLBuild"
            )));
        }
        None => {
            return Err(parse_error(format!(
                "has no {VERSION_FIELD}, so it is not SQLBuild's semantic.json"
            )));
        }
    }
    let compiled: CompiledSemantics =
        serde_json::from_value(value).map_err(|error| parse_error(error.to_string()))?;
    let file: String = path
        .file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned();
    let files: Vec<(String, SemanticFile)> = compiled
        .documents
        .into_iter()
        .map(SemanticDocument::into_file)
        .collect();
    Ok(lower_project(
        ProjectFormat::SqlBuild,
        (compiled.time_spine, (&file, TIME_SPINE_ITEM)),
        files,
    ))
}
