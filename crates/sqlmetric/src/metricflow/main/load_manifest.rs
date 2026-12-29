//! `load_manifest`: reads a MetricFlow `semantic_manifest.json`, as dbt writes it, into the IR.

use std::path::Path;

use crate::ir::models::SemanticProject;
use crate::ir::types::ProjectFormat;
use crate::metricflow::_helpers::column_types::read_types;
use crate::metricflow::_helpers::lowering::phases::{
    lower_metrics, lower_models, lower_views, read_manifest,
};
use crate::metricflow::_helpers::lowering::pruning::prune_left_out;
use crate::metricflow::_helpers::lowering::spine::lower_time_spine;
use crate::metricflow::models::Manifest;
use crate::project::errors::LoadError;
use crate::project::models::LoadedProject;

/// Reads the manifest at `path`: measures become hidden base metrics of their models, saved queries views.
pub fn load_manifest(path: &Path) -> Result<LoadedProject, LoadError> {
    let manifest: Manifest = read_manifest(path)?;
    let file: String = path
        .file_name()
        .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
        .into_owned();
    let (semantic_models, measures, model_diagnostics) = lower_models(&manifest, &file);
    let (metrics, left_out, metric_diagnostics) = lower_metrics(&manifest, measures, &file);
    let (views, view_diagnostics) = lower_views(&manifest, &file);
    let (metrics, views, pruned) = prune_left_out(metrics, views, left_out);
    let (time_spine, spine_diagnostics) = lower_time_spine(&manifest.project_configuration, &file);
    let mut loaded = LoadedProject {
        project: SemanticProject {
            format: ProjectFormat::MetricFlow,
            semantic_models,
            metrics,
            views,
            time_spine,
        },
        diagnostics: [
            model_diagnostics,
            metric_diagnostics,
            view_diagnostics,
            pruned,
            spine_diagnostics,
        ]
        .concat(),
    };
    read_types(path, &mut loaded)?;
    Ok(loaded)
}
