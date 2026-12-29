//! `translate`: a planned query written for another warehouse.

use std::collections::BTreeMap;

use serde_json::{Map, Value};
use sqlbabel_convert::duckdb::analysis::main::analyze_project::analyze_project;
use sqlbabel_convert::duckdb::conversion::models::{Converted, DuckdbOptions, ProjectBindings};
use sqlbabel_syntax::tokens::models::Dialect as Target;

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::expressions::main::relation_parts::relation_parts;
use crate::planner::_helpers::view::is_identifier;
use crate::planner::main::check_dialect::check_dialect;
use crate::planner::models::{DialectSql, PlannedQuery};
use crate::planner::types::{Dialect, Planning};

/// Translate a query with the same source type policy used to plan it.
pub fn translate(
    planned: &PlannedQuery,
    dialect: Dialect,
    planning: Planning,
) -> Result<DialectSql, Diagnostic> {
    check_dialect(dialect)?;
    let (name, target) = match dialect {
        Dialect::Duckdb => {
            return Ok(DialectSql {
                dialect,
                output_mapping: BTreeMap::new(),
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
    let tables = source_tables(planned, dialect, planning)?;
    let output_mapping = match dialect {
        Dialect::Bigquery => bigquery_outputs(&planned.columns)?,
        _ => BTreeMap::new(),
    };
    let bindings = ProjectBindings {
        tables: &tables,
        outputs: (dialect == Dialect::Bigquery).then_some(&output_mapping),
    };
    let converted: Converted =
        analyze_project(&planned.sql, bindings, (target, DuckdbOptions::default())).map_err(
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
    if dialect == Dialect::Bigquery
        && converted.columns.iter().map(|(name, _)| name).ne(planned
            .columns
            .iter()
            .map(|name| output_mapping.get(name).unwrap_or(name)))
    {
        return Err(Diagnostic::error(
            DiagnosticCode::Untranslatable,
            "BigQuery result columns do not match the planned output mapping".to_owned(),
            None,
        ));
    }
    Ok(DialectSql {
        dialect,
        output_mapping,
        setup: converted.setup,
        sql: converted.sql,
    })
}

/// Only ClickHouse binds a logical source to a separate, explicitly named table.
fn source_tables(
    planned: &PlannedQuery,
    dialect: Dialect,
    planning: Planning,
) -> Result<Map<String, Value>, Diagnostic> {
    let mut tables = Map::new();
    let mut sources: BTreeMap<String, &String> = BTreeMap::new();
    let mut destinations: BTreeMap<&[String; 2], &String> = BTreeMap::new();
    for (relation, columns) in &planned.declared {
        let parts = relation_parts(relation);
        let key = if planning == Planning::Target {
            let names = parts.as_deref().unwrap_or_default();
            if names.is_empty() || !names.iter().all(|name| is_identifier(name)) {
                return Err(Diagnostic::error(
                    DiagnosticCode::Untranslatable,
                    format!("cannot match `{relation}` to a plain target table name"),
                    None,
                ));
            };
            let key = names.join(".");
            if let Some(other) = sources.insert(key.to_ascii_lowercase(), relation) {
                return Err(Diagnostic::error(
                    DiagnosticCode::Untranslatable,
                    format!("`{other}` and `{relation}` both match target table `{key}`"),
                    None,
                ));
            }
            key
        } else {
            relation.clone()
        };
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
        tables.insert(key, table);
    }
    Ok(tables)
}

/// Check all output names, including unchanged labels such as `order__channel`.
fn bigquery_outputs(columns: &[String]) -> Result<BTreeMap<String, String>, Diagnostic> {
    let mut outputs: BTreeMap<String, String> = BTreeMap::new();
    let mut seen: BTreeMap<String, &String> = BTreeMap::new();
    for label in columns {
        let physical = if label.contains('.') {
            label.replace(['.', ':'], "__")
        } else {
            label.clone()
        };
        if let Some(previous) = seen.insert(physical.to_lowercase(), label) {
            return Err(Diagnostic::error(
                DiagnosticCode::Untranslatable,
                format!(
                    "BigQuery output labels `{previous}` and `{label}` both map to `{physical}`"
                ),
                None,
            ));
        }
        if physical != *label {
            outputs.insert(label.clone(), physical);
        }
    }
    Ok(outputs)
}
