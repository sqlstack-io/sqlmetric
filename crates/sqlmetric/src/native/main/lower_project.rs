//! `lower_project`: semantic files, already read, and a time spine lowered into one project.

use crate::diagnostics::models::Diagnostic;
use crate::expressions::main::relation_parts::relation_parts;
use crate::ir::models::{SemanticProject, TimeSpine};
use crate::ir::types::ProjectFormat;
use crate::native::_helpers::lowering::file::lower_semantic_file;
use crate::native::_helpers::lowering::settings::lower_time_spine;
use crate::native::models::{LoweredFile, SemanticFile, TimeSpineEntry};
use crate::project::models::LoadedProject;

/// The project of `format` that `files`, each named as diagnostics show it, and `time_spine`, declared as `item` of `file`, define.
pub(crate) fn lower_project(
    format: ProjectFormat,
    (time_spine, (file, item)): (Option<TimeSpineEntry>, (&str, &str)),
    files: Vec<(String, SemanticFile)>,
) -> LoadedProject {
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    let time_spine: Option<TimeSpine> =
        match time_spine.map(|entry| lower_time_spine(entry, (file, item))) {
            Some(Ok(time_spine)) => Some(time_spine),
            Some(Err(diagnostic)) => {
                diagnostics.push(diagnostic);
                None
            }
            None => None,
        };
    let mut project: SemanticProject = SemanticProject {
        format,
        physical_relations: Default::default(),
        semantic_models: Vec::new(),
        metrics: Vec::new(),
        views: Vec::new(),
        time_spine,
    };
    for (name, semantic_file) in files {
        let lowered: LoweredFile = lower_semantic_file(&name, semantic_file);
        project.semantic_models.extend(lowered.semantic_models);
        project.metrics.extend(lowered.metrics);
        project.views.extend(lowered.views);
        diagnostics.extend(lowered.diagnostics);
    }
    for relation in project
        .semantic_models
        .iter()
        .map(|model| &model.relation)
        .chain(project.time_spine.iter().map(|spine| &spine.relation))
    {
        if let Some(parts) = relation_parts(relation)
            && let Ok(pair) = parts.try_into()
        {
            project.physical_relations.insert(relation.clone(), pair);
        }
    }
    LoadedProject {
        project,
        diagnostics,
    }
}
