//! `to_dialect`: a planned query written for another warehouse.

use serde_json::{Map, Value};
use sqlbabel_convert::duckdb::analysis::main::analyze_project::analyze_project;
use sqlbabel_convert::duckdb::conversion::models::{Converted, DuckdbOptions};
use sqlbabel_syntax::tokens::models::Dialect as Target;

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::planner::models::{DialectSql, PlannedQuery};
use crate::planner::types::Dialect;

/// `planned` in `dialect`, through SQLBabel's strict conversions over the column types its relations declare, or why no proven conversion writes it; a relation that declares none is refused.
pub fn to_dialect(planned: &PlannedQuery, dialect: Dialect) -> Result<DialectSql, Diagnostic> {
    let name: &str = match dialect {
        Dialect::Duckdb => "DuckDB",
        Dialect::Bigquery => "BigQuery",
        Dialect::Databricks => "Databricks",
    };
    let target: Target = match dialect {
        Dialect::Duckdb => {
            return Ok(DialectSql {
                dialect,
                setup: Vec::new(),
                sql: planned.sql.clone(),
            });
        }
        Dialect::Bigquery => Target::BigQuery,
        Dialect::Databricks => Target::Databricks,
    };
    let tables: Map<String, Value> = planned
        .declared
        .iter()
        .map(|(relation, columns)| (relation.clone(), declared_table(columns)))
        .collect();
    let converted: Converted =
        analyze_project(&planned.sql, &tables, (target, DuckdbOptions::default())).map_err(
            |refusal| {
                Diagnostic::error(
                    DiagnosticCode::Untranslatable,
                    format!(
                        "the query has no proven translation to {} yet: {}: {}",
                        name, refusal.category, refusal.reason
                    ),
                    None,
                )
            },
        )?;
    Ok(DialectSql {
        dialect,
        setup: converted.setup,
        sql: converted.sql,
    })
}

/// A relation's columns as SQLBabel's table declarations read them: `[[name, type], ...]`.
fn declared_table(columns: &[(String, String)]) -> Value {
    Value::Array(
        columns
            .iter()
            .map(|(name, data_type)| Value::from(vec![name.clone(), data_type.clone()]))
            .collect(),
    )
}
