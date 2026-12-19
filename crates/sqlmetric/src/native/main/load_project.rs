//! `load_project`: reads a native project, `sqlmetric.toml` and `semantic/*.toml`, into the IR.

use std::path::{Path, PathBuf};

use crate::ir::types::ProjectFormat;
use crate::native::_helpers::reading::files::{read_toml, semantic_files};
use crate::native::constants::PROJECT_FILE;
use crate::native::main::lower_project::lower_project;
use crate::native::models::{ProjectFile, SemanticFile};
use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;

/// Reads the project rooted at `root`; definitions that cannot be lowered become diagnostics.
pub fn load_project(root: &Path) -> Result<LoadedProject, LoadError> {
    let project_path: PathBuf = root.join(PROJECT_FILE);
    if !project_path.is_file() {
        return Err(LoadError::MissingProjectFile(root.to_path_buf()));
    }
    let settings: ProjectFile = read_toml(&project_path)?;
    let mut files: Vec<(String, SemanticFile)> = Vec::new();
    for path in semantic_files(root)? {
        let file: SemanticFile = read_toml(&path)?;
        let relative: &Path = path.strip_prefix(root).unwrap_or(&path);
        files.push((relative.to_string_lossy().replace('\\', "/"), file));
    }
    Ok(lower_project(
        ProjectFormat::Native,
        (
            settings.semantic.time_spine,
            (PROJECT_FILE, "semantic.time_spine"),
        ),
        files,
    ))
}
