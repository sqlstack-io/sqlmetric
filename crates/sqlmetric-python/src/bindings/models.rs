//! What the `sqlmetric` package sends `sqlmetric._native`, and the answers it returns as JSON.

use std::collections::BTreeMap;

use pyo3::pyclass;
use serde::{Deserialize, Serialize};
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::ir::types::Materialization;
use sqlmetric::project::models::LoadedProject;

/// A project read for Python, with the problems reading it found; immutable, so one may be shared between threads.
#[pyclass(frozen, module = "sqlmetric._native", name = "Project")]
#[derive(Debug)]
pub struct NativeProject {
    pub(crate) loaded: LoadedProject,
}

/// A metric query as `sqlmetric.Query` sends it.
#[derive(Debug, Deserialize)]
pub struct QueryRequest {
    pub metrics: Vec<String>,
    pub group_by: Vec<String>,
    #[serde(rename = "where")]
    pub filters: Vec<FilterRequest>,
    pub start_time: Option<String>,
    pub end_time: Option<String>,
    pub view: Option<String>,
    pub context: BTreeMap<String, ValueRequest>,
}

/// One entry of a query's `where`: a condition in SQL, or a `sqlmetric.Filter`.
#[derive(Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum FilterRequest {
    /// A condition in SQL, in the subset a query's filters may use.
    Sql { sql: String },
    /// A dimension compared with values, which are bound as literals.
    Structured {
        dimension: String,
        op: String,
        values: Vec<ValueRequest>,
    },
}

/// A caller's value, typed as Python typed it: text, a whole number, a decimal by its digits or a boolean.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum ValueRequest {
    Text(String),
    Integer(i64),
    Decimal(String),
    Boolean(bool),
}

/// An answer: its value, or the diagnostics saying why there is none.
#[derive(Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer<T> {
    Ok(T),
    Error(Vec<Diagnostic>),
}

/// A query compiled to one dialect.
#[derive(Debug, Serialize)]
pub struct CompiledAnswer {
    pub dialect: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub output_mapping: BTreeMap<String, String>,
    pub sql: String,
    pub setup: Vec<String>,
    pub columns: Vec<String>,
    pub metric_columns: Vec<String>,
}

/// A semantic view's export: the relation it writes and the query filling it in one dialect, with DuckDB's statements writing it when the dialect is DuckDB.
#[derive(Debug, Serialize)]
pub struct ExportAnswer {
    pub view: String,
    pub relation: String,
    pub materialized: Materialization,
    pub dialect: String,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub output_mapping: BTreeMap<String, String>,
    pub sql: String,
    pub setup: Vec<String>,
    pub columns: Vec<String>,
    pub metric_columns: Vec<String>,
    pub statements: Vec<String>,
}
