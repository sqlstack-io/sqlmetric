//! The phases of reading a manifest: the file, then its models, metrics and saved queries.

use std::path::Path;

use crate::diagnostics::models::Diagnostic;
use crate::ir::models::{Metric, SemanticModel, SemanticView};
use crate::metricflow::_helpers::lowering::measures::{is_defined, model_measures};
use crate::metricflow::_helpers::lowering::metric::lower_mf_metric;
use crate::metricflow::_helpers::lowering::model::lower_semantic_model;
use crate::metricflow::_helpers::lowering::view::lower_saved_query;
use crate::metricflow::models::{LoweredMetric, LoweredModel, Manifest};
use crate::project::errors::LoadError;

/// The manifest at `path`, parsed.
pub(crate) fn read_manifest(path: &Path) -> Result<Manifest, LoadError> {
    let text: String = std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_path_buf(),
        source,
    })?;
    serde_json::from_str(&text).map_err(|error| LoadError::Parse {
        path: path.to_path_buf(),
        message: error.to_string(),
    })
}

/// The manifest's semantic models, their measures as hidden metrics, and what could not be lowered.
pub(crate) fn lower_models(
    manifest: &Manifest,
    file: &str,
) -> (Vec<SemanticModel>, Vec<Metric>, Vec<Diagnostic>) {
    let mut models: Vec<SemanticModel> = Vec::new();
    let mut metrics: Vec<Metric> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for model in manifest.semantic_models.iter().flatten() {
        let lowered: LoweredModel = lower_semantic_model(model, file);
        models.push(lowered.model);
        metrics.extend(lowered.metrics);
        diagnostics.extend(lowered.diagnostics);
    }
    (models, metrics, diagnostics)
}

/// `measures` with the manifest's metrics added, the names of those left out, and the diagnostics.
pub(crate) fn lower_metrics(
    manifest: &Manifest,
    measures: Vec<Metric>,
    file: &str,
) -> (Vec<Metric>, Vec<String>, Vec<Diagnostic>) {
    let by_model: Vec<(String, String)> = manifest
        .semantic_models
        .iter()
        .flatten()
        .flat_map(model_measures)
        .collect();
    let custom_grains: Vec<String> = manifest
        .project_configuration
        .time_spines
        .iter()
        .flatten()
        .flat_map(|spine| spine.custom_granularities.iter().flatten())
        .filter_map(|grain| grain.get("name").and_then(serde_json::Value::as_str))
        .map(str::to_owned)
        .collect();
    let mut metrics: Vec<Metric> = measures;
    let mut left_out: Vec<String> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for metric in manifest.metrics.iter().flatten() {
        let lowered: LoweredMetric = lower_mf_metric(metric, (&by_model, &custom_grains), file);
        if lowered.metrics.is_empty() {
            left_out.push(metric.name.clone());
        }
        let new: Vec<Metric> = lowered
            .metrics
            .into_iter()
            .filter(|candidate| !is_defined(&metrics, candidate))
            .collect();
        metrics.extend(new);
        diagnostics.extend(lowered.diagnostics);
    }
    (metrics, left_out, diagnostics)
}

/// The manifest's saved queries as views, and what could not be lowered or is ignored.
pub(crate) fn lower_views(manifest: &Manifest, file: &str) -> (Vec<SemanticView>, Vec<Diagnostic>) {
    let mut views: Vec<SemanticView> = Vec::new();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();
    for query in manifest.saved_queries.iter().flatten() {
        match lower_saved_query(query, file) {
            Ok((view, warnings)) => {
                views.push(view);
                diagnostics.extend(warnings);
            }
            Err(diagnostic) => diagnostics.push(diagnostic),
        }
    }
    (views, diagnostics)
}
