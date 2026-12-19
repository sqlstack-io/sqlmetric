//! `target/semantic.json` as SQLBuild writes it: one document per source file, each shaped like a semantic file.

use std::collections::BTreeMap;

use serde::Deserialize;

use crate::native::models::{
    MetricEntry, SemanticFile, SemanticModelEntry, TimeSpineEntry, ViewEntry,
};

/// The whole file.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CompiledSemantics {
    /// The format's version, which a reader checks before anything else.
    #[serde(rename = "semantic_version")]
    pub _semantic_version: u64,
    /// The time spine, with its model resolved to the relation SQLBuild builds.
    pub time_spine: Option<TimeSpineEntry>,
    /// Each project file that declares semantics, in path order.
    #[serde(default)]
    pub documents: Vec<SemanticDocument>,
}

/// What one project file declares: a model header's model and metrics, or a semantic file's metrics and views.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SemanticDocument {
    /// The project-relative path of the file, such as `sql/models/fct_orders.sql`.
    pub path: String,
    #[serde(default)]
    pub semantic_model: BTreeMap<String, SemanticModelEntry>,
    #[serde(default)]
    pub metric: BTreeMap<String, MetricEntry>,
    #[serde(default)]
    pub semantic_view: BTreeMap<String, ViewEntry>,
}

impl SemanticDocument {
    /// Its path, and its declarations as a semantic file.
    pub(crate) fn into_file(self) -> (String, SemanticFile) {
        (
            self.path,
            SemanticFile {
                semantic_model: self.semantic_model,
                metric: self.metric,
                semantic_view: self.semantic_view,
            },
        )
    }
}
