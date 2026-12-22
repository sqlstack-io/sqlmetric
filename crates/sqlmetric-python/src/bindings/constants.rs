//! The names the `sqlmetric` package passes `sqlmetric._native`.

use sqlmetric::planner::types::Dialect;

/// A SQLMetric project directory, with its `sqlmetric.toml`.
pub(crate) const NATIVE_FORMAT: &str = "sqlmetric";

/// MetricFlow's `semantic_manifest.json`.
pub(crate) const METRICFLOW_FORMAT: &str = "metricflow";

/// SQLBuild's `semantic.json`.
pub(crate) const SQLBUILD_FORMAT: &str = "sqlbuild";

/// Each dialect sqlmetric writes, by the name Python gives it.
pub(crate) const DIALECTS: [(&str, Dialect); 3] = [
    ("duckdb", Dialect::Duckdb),
    ("bigquery", Dialect::Bigquery),
    ("databricks", Dialect::Databricks),
];
