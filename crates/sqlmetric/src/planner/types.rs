//! Planner kinds.

use serde::Serialize;

/// The SQL dialect a planned query is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    /// DuckDB, the planner's own dialect.
    #[default]
    Duckdb,
    /// Google BigQuery.
    Bigquery,
    /// Databricks SQL.
    Databricks,
}
