//! The cases the MetricFlow reader tests run.

use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::{MetricDefinition, StageModifiers};
use sqlmetric::ir::types::Aggregation;

/// A declared spine type and the catalog entry for the same column.
pub(crate) struct MetadataTestCase {
    pub description: &'static str,
    pub catalog_type: &'static str,
    pub amount_type: &'static str,
    pub expected_result: Result<(&'static str, &'static str), &'static str>,
}

/// A metric of the shop manifest and the IR it lowers to.
pub(crate) struct MetricTestCase {
    pub description: &'static str,
    pub model: Option<&'static str>,
    pub metric: &'static str,
    pub expected_definition: MetricDefinition,
    pub expected_stage: StageModifiers,
    pub expected_filters: Vec<String>,
    pub expected_hidden: bool,
}

/// A manifest, the models, metrics and views it lowers to, and the errors and warnings it reports.
pub(crate) struct FixtureTestCase {
    pub description: &'static str,
    pub path: &'static str,
    pub expected_counts: (usize, usize, usize),
    pub expected_severities: (usize, usize),
}

/// A saved query of the shop manifest and the view dimensions and filters it lowers to.
pub(crate) struct ViewTestCase {
    pub description: &'static str,
    pub view: &'static str,
    pub expected_dimensions: Vec<String>,
    pub expected_filters: Vec<String>,
}

/// A semantic model of the shop manifest and its relation, validity window and default time dimension.
pub(crate) struct ModelTestCase {
    pub description: &'static str,
    pub model: &'static str,
    pub expected_relation: &'static str,
    pub expected_validity: Option<(&'static str, &'static str)>,
    pub expected_default_time: Option<&'static str>,
}

/// The shop manifest with one text replaced once.
pub(crate) struct ManifestEdit {
    pub from: &'static str,
    pub to: &'static str,
}

/// A broken shop manifest, the error diagnostics it reports, each with a message fragment, and the metrics its project then leaves out.
pub(crate) struct BrokenManifestTestCase {
    pub description: &'static str,
    pub edits: &'static [ManifestEdit],
    pub expected_errors: &'static [(DiagnosticCode, &'static str)],
    pub expected_warnings: &'static [&'static str],
    pub expected_left_out: &'static [&'static str],
}

/// A template written as web_revenue's second filter, and the filter it lowers to, or none when it is left out.
pub(crate) struct TemplateTestCase {
    pub description: &'static str,
    pub template: &'static str,
    pub expected_filter: Option<&'static str>,
}

/// A manifest that does not load, and a fragment of the error that stops it.
pub(crate) struct ManifestLoadFailureTestCase {
    pub description: &'static str,
    pub edit: ManifestEdit,
    pub expected_error: &'static str,
}

/// A metric of a MetricFlow manifest, and the aggregation `metric_aggregation` gives it.
pub(crate) struct AggregationTestCase {
    pub description: &'static str,
    pub reference: &'static str,
    pub expected_aggregation: Option<Aggregation>,
}
