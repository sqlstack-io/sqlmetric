//! `to_dialect`: a planned query written for another warehouse.

use std::collections::BTreeMap;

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
    let tables = source_tables(planned, dialect)?;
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

/// Only ClickHouse binds a logical source to a separate, explicitly named table.
fn source_tables(
    planned: &PlannedQuery,
    dialect: Dialect,
) -> Result<Map<String, Value>, Diagnostic> {
    let mut tables = Map::new();
    let mut destinations: BTreeMap<&[String; 2], &String> = BTreeMap::new();
    for (relation, columns) in &planned.declared {
        let parts = relation_parts(relation);
        let key = parts
            .as_ref()
            .map_or_else(|| relation.clone(), |parts| parts.join("."));
        let table = if dialect == Dialect::Clickhouse {
            let invalid = |part: &String| part.is_empty() || part.contains('.');
            let physical = planned
                .physical_relations
                .get(relation)
                .filter(|path| !path.iter().any(invalid));
            let Some(path) =
                physical.filter(|_| parts.is_some_and(|names| !names.iter().any(invalid)))
            else {
                return Err(Diagnostic::error(
                    DiagnosticCode::Untranslatable,
                    format!("no unambiguous ClickHouse database and table for `{relation}`"),
                    None,
                ));
            };
            if let Some(other) = destinations.insert(path, relation) {
                return Err(Diagnostic::error(
                    DiagnosticCode::Untranslatable,
                    format!(
                        "`{other}` and `{relation}` both map to ClickHouse table `{}`",
                        path.join(".")
                    ),
                    None,
                ));
            }
            serde_json::json!({"physical":path,"columns":columns})
        } else {
            serde_json::json!(columns)
        };
        if tables.get(&key).is_some_and(|known| known != &table) {
            return Err(Diagnostic::error(
                DiagnosticCode::Untranslatable,
                format!("conflicting column declarations for `{relation}`"),
                None,
            ));
        }
        tables.insert(key, table);
    }
    Ok(tables)
}
