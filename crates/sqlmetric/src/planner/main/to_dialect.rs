//! `to_dialect`: a planned query written for another warehouse.

use serde_json::{Map, Value};
use sqlbabel_convert::duckdb::analysis::main::analyze_project::analyze_project;
use sqlbabel_convert::duckdb::conversion::models::{Converted, DuckdbOptions};
use sqlbabel_syntax::tokens::models::Dialect as Target;

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::relation_parts::relation_parts;
use crate::planner::main::check_dialect::check_dialect;
use crate::planner::models::{DialectSql, PlannedQuery};
use crate::planner::types::Dialect;

/// `planned` in `dialect`, through SQLBabel's strict conversions over the column types its relations declare, or why no proven conversion writes it; a relation the query reads that declares none is refused, naming it.
pub fn to_dialect(planned: &PlannedQuery, dialect: Dialect) -> Result<DialectSql, Diagnostic> {
    check_dialect(dialect)?;
    let (name, target) = match dialect {
        Dialect::Duckdb => {
            return Ok(DialectSql {
                dialect,
                setup: Vec::new(),
                sql: planned.sql.clone(),
            });
        }
        Dialect::Snowflake => ("Snowflake", Target::Snowflake),
        Dialect::Bigquery => ("BigQuery", Target::BigQuery),
        Dialect::Clickhouse => ("ClickHouse", Target::ClickHouse),
        Dialect::Databricks => ("Databricks", Target::Databricks),
    };
    if let Some(untyped) = planned
        .reads
        .iter()
        .find(|relation: &&String| !planned.declared.contains_key(*relation))
    {
        return Err(Diagnostic::error(
            DiagnosticCode::Untranslatable,
            format!(
                "the query has no proven translation to {name} yet: `{untyped}` has no column types; \
                 pass --target with a DuckDB database containing that relation"
            ),
            None,
        ));
    }
    let mut tables = Map::new();
    for (relation, columns) in &planned.declared {
        let key =
            relation_parts(relation).map_or_else(|| relation.clone(), |parts| parts.join("."));
        let table = declared_table(columns);
        if tables.get(&key).is_some_and(|known| known != &table) {
            return Err(Diagnostic::error(
                DiagnosticCode::Untranslatable,
                format!("conflicting column declarations for `{relation}`"),
                None,
            ));
        }
        tables.insert(key, table);
    }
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
