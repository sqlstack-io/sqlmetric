//! `load_project`: reads a native project, `sqlmetric.toml` and `semantic/*.toml`, into the IR.

use std::path::{Path, PathBuf};

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::{SemanticProject, TimeSpine};
use crate::ir::types::ProjectFormat;
use crate::native::_helpers::lowering::file::lower_semantic_file;
use crate::native::_helpers::lowering::settings::lower_time_spine;
use crate::native::_helpers::reading::files::{read_toml, semantic_files};
use crate::native::constants::PROJECT_FILE;
use crate::native::models::{LoweredFile, ProjectFile, SemanticFile};
use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;

/// Reads the project rooted at `root`; definitions that cannot be lowered become diagnostics.
pub fn load_project(root: &Path) -> Result<LoadedProject, LoadError> {
    let project_path: PathBuf = root.join(PROJECT_FILE);
    if !project_path.is_file() {
        return Err(LoadError::MissingProjectFile(root.to_path_buf()));
    }
    let settings: ProjectFile = read_toml(&project_path)?;
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let time_spine: Option<TimeSpine> = match settings.semantic.time_spine.map(lower_time_spine) {
        Some(Ok(time_spine)) => Some(time_spine),
        Some(Err(diagnostic)) => {
            diagnostics.push(diagnostic);
            None
        }
        None => None,
    };
    let mut project: SemanticProject = SemanticProject {
        format: ProjectFormat::Native,
        semantic_models: Vec::new(),
        metrics: Vec::new(),
        views: Vec::new(),
        time_spine,
        row_policies: Vec::new(),
    };
    for path in semantic_files(root)? {
        let file: SemanticFile = read_toml(&path)?;
        let relative: &Path = path.strip_prefix(root).unwrap_or(&path);
        let lowered: LoweredFile =
            lower_semantic_file(&relative.to_string_lossy().replace('\\', "/"), file);
        project.semantic_models.extend(lowered.semantic_models);
        project.metrics.extend(lowered.metrics);
        project.views.extend(lowered.views);
        project.row_policies.extend(lowered.row_policies);
        diagnostics.extend(lowered.diagnostics);
    }
    Ok(LoadedProject {
        project,
        diagnostics,
    })
}
