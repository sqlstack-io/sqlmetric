//! `load_manifest`: reads a MetricFlow `semantic_manifest.json`, as dbt writes it, into the IR.

use std::collections::BTreeMap;
use std::path::Path;

use crate::ir::models::SemanticProject;
use crate::ir::types::ProjectFormat;
use crate::metricflow::_helpers::lowering::column_types::read_types;
use crate::metricflow::_helpers::lowering::model::relation;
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
    let loaded = LoadedProject {
        project: SemanticProject {
            format: ProjectFormat::MetricFlow,
            physical_relations: physical_relations(&manifest),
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
    read_types(path, loaded)
}

/// A missing schema or contradictory node makes that logical name unusable as a physical path.
fn physical_relations(manifest: &Manifest) -> BTreeMap<String, [String; 2]> {
    let mut paths: BTreeMap<String, Option<[String; 2]>> = BTreeMap::new();
    for node in manifest
        .semantic_models
        .iter()
        .flatten()
        .map(|model| &model.node_relation)
        .chain(
            manifest
                .project_configuration
                .time_spines
                .iter()
                .flatten()
                .map(|spine| &spine.node_relation),
        )
    {
        let path = node
            .schema_name
            .as_ref()
            .map(|schema| [schema.clone(), node.alias.clone()]);
        let known = paths.entry(relation(node)).or_insert_with(|| path.clone());
        if *known != path {
            *known = None;
        }
    }
    paths
        .into_iter()
        .filter_map(|(key, path)| Some((key, path?)))
        .collect()
}
