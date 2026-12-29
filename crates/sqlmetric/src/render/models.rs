//! The JSON documents the renderers write, each with its fields in alphabetical order.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::diagnostics::models::Diagnostic;
use crate::ir::types::Materialization;
use crate::planner::types::Dialect;

/// The JSON of a bare `compile`.
#[derive(Debug, Serialize)]
pub(crate) struct SummaryJson<'render> {
    /// Every diagnostic.
    pub diagnostics: &'render [Diagnostic],
    /// How many metrics the project defines.
    pub metrics: usize,
    /// Whether no diagnostic is an error.
    pub ok: bool,
    /// How many semantic models the project defines.
    pub semantic_models: usize,
    /// How many semantic views the project defines.
    pub views: usize,
}

/// The JSON of a compiled query.
#[derive(Debug, Serialize)]
pub(crate) struct CompiledJson<'render> {
    /// The result's columns.
    pub columns: &'render [String],
    /// The dialect written.
    pub dialect: Dialect,
    /// The columns holding metric values.
    pub metrics: &'render [String],
    /// Logical labels mapped to physical column names.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub output_mapping: &'render BTreeMap<String, String>,
    /// The statements to run first.
    pub setup: &'render [String],
    /// The query.
    pub sql: &'render str,
}

/// The JSON of a view's export.
#[derive(Debug, Serialize)]
pub(crate) struct ExportJson<'render> {
    /// The columns of the view's query.
    pub columns: &'render [String],
    /// A table or a view.
    pub materialized: Materialization,
    /// The relations the query reads.
    pub reads: &'render [String],
    /// The relation written.
    pub relation: &'render str,
    /// The view's query.
    pub sql: &'render str,
    /// The statements that write the relation.
    pub statements: &'render [String],
    /// The view exported.
    pub view: &'render str,
}
