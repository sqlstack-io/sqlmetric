//! `to_dialect`: a planned query written for another warehouse.

use sqlbabel_convert::duckdb::analysis::main::analyze::analyze;
use sqlbabel_convert::duckdb::analysis::main::analyze_databricks::analyze_databricks;
use sqlbabel_convert::duckdb::conversion::models::{Converted, DuckdbOptions};

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::planner::models::{DialectSql, PlannedQuery};
use crate::planner::types::Dialect;

/// `planned` in `dialect`, through SQLBabel's strict conversions, or why no proven conversion writes it.
pub fn to_dialect(planned: &PlannedQuery, dialect: Dialect) -> Result<DialectSql, Diagnostic> {
    let name: &str = match dialect {
        Dialect::Duckdb => "DuckDB",
        Dialect::Bigquery => "BigQuery",
        Dialect::Databricks => "Databricks",
    };
    let converted: Converted = match dialect {
        Dialect::Duckdb => {
            return Ok(DialectSql {
                dialect,
                setup: Vec::new(),
                sql: planned.sql.clone(),
            });
        }
        Dialect::Bigquery => analyze(&planned.sql, DuckdbOptions::default()),
        Dialect::Databricks => analyze_databricks(&planned.sql),
    }
    .map_err(|refusal| {
        Diagnostic::error(
            DiagnosticCode::Untranslatable,
            format!(
                "the query has no proven translation to {} yet: {}: {}",
                name, refusal.category, refusal.reason
            ),
            None,
        )
    })?;
    Ok(DialectSql {
        dialect,
        setup: converted.setup,
        sql: converted.sql,
    })
}
