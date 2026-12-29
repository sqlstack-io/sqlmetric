//! Planner kinds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Typed source columns keyed by the relation used in the plan.
pub(crate) type DeclaredSources = BTreeMap<String, Vec<(String, String)>>;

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
