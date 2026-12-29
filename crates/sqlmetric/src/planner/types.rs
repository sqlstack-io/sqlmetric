//! Planner kinds.

use serde::{Deserialize, Serialize};

/// The SQL dialect a planned query is written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[cfg_attr(feature = "clap", derive(clap::ValueEnum))]
#[serde(rename_all = "snake_case")]
pub enum Dialect {
    /// DuckDB, the planner's own dialect.
    #[default]
    Duckdb,
    /// Snowflake SQL.
    Snowflake,
    /// Google BigQuery.
    Bigquery,
    /// ClickHouse SQL (support in progress).
    Clickhouse,
    /// Databricks SQL.
    Databricks,
}
