//! Planner kinds.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Typed source columns keyed by the relation used in the plan.
pub(crate) type DeclaredSources = BTreeMap<String, Vec<(String, String)>>;

/// Whether planning requires the types supplied by optional warehouse metadata.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Planning {
    /// Plan DuckDB SQL without relying on partial dbt declarations or a typed spine.
    Duckdb,
    /// Check the columns read against partial declarations and validate the spine type.
    Warehouse,
    /// Apply warehouse checks and match quoted identifiers to a DuckDB target's catalog keys.
    Target,
}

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
