//! A Semantic SQL statement as a metric query of its view, and its plan in the statement's column order.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::SemanticProject;
use crate::planner::models::{MetricQuery, PlannedQuery};
use crate::resolve::main::resolve_metric::resolve_metric;
use crate::semantic_sql::models::{Grouped, Grouping, SemanticStatement};

/// The metric query `statement` asks of its view, or why its `GROUP BY` is not exactly its dimensions.
pub(crate) fn statement_query(
    project: &SemanticProject,
    statement: &SemanticStatement,
) -> Result<MetricQuery, Diagnostic> {
    let (metrics, dimensions): (Vec<String>, Vec<String>) = statement
        .names
        .iter()
        .cloned()
        .partition(|name| resolve_metric(project, name, None).is_some());
    let mut grouped: Vec<String> = grouped_names(statement, &dimensions)?
        .iter()
        .map(|name| name.to_lowercase())
        .collect();
    let mut expected: Vec<String> = dimensions.iter().map(|name| name.to_lowercase()).collect();
    grouped.sort();
    expected.sort();
    if grouped != expected {
        return Err(invalid(format!(
            "GROUP BY must list exactly the selected dimensions ({}), by name, by position or as ALL; \
             a selected name that is no metric is read as a dimension",
            dimensions.join(", ")
        )));
    }
    Ok(MetricQuery {
        view: Some(statement.view.clone()),
        metrics,
        group_by: dimensions,
        filters: statement.filter.iter().cloned().collect(),
        start_time: None,
        end_time: None,
        context: Default::default(),
    })
}

/// The names `GROUP BY` lists, with `ALL` as every selected dimension.
fn grouped_names(
    statement: &SemanticStatement,
    dimensions: &[String],
) -> Result<Vec<String>, Diagnostic> {
    match &statement.grouping {
        Grouping::None => Ok(Vec::new()),
        Grouping::All => Ok(dimensions.to_vec()),
        Grouping::Items(items) => items
            .iter()
            .map(|item| grouped_name(statement, item))
            .collect(),
    }
}

/// The selected name one `GROUP BY` item names.
fn grouped_name(statement: &SemanticStatement, item: &Grouped) -> Result<String, Diagnostic> {
    match item {
        Grouped::Name(name) => Ok(name.clone()),
        Grouped::Position(position) => position
            .checked_sub(1)
            .and_then(|index| statement.names.get(index))
            .cloned()
            .ok_or_else(|| invalid(format!("GROUP BY {position} is not a select-list position"))),
    }
}

/// `planned` with its columns in `names`' order, as the statement selects them.
pub(crate) fn in_select_order(planned: PlannedQuery, names: &[String]) -> PlannedQuery {
    let parts = |name: &String| -> Vec<String> {
        if planned.columns.contains(name) {
            return vec![name.clone()];
        }
        let prefix: String = format!("{name}__");
        planned
            .columns
            .iter()
            .filter(|column| column.starts_with(&prefix) && !names.contains(column))
            .cloned()
            .collect()
    };
    let names: Vec<String> = names.iter().flat_map(parts).collect();
    let columns: Vec<String> = names
        .iter()
        .map(|name| format!("\"{}\"", name.replace('"', "\"\"")))
        .collect();
    PlannedQuery {
        sql: format!(
            "SELECT {}\nFROM (\n{}\n) AS semantic",
            columns.join(", "),
            planned.sql
        ),
        columns: names,
        metrics: planned.metrics,
        reads: planned.reads,
        declared: planned.declared,
    }
}

/// An error about the statement's shape.
pub(crate) fn invalid(message: String) -> Diagnostic {
    Diagnostic::error(
        DiagnosticCode::InvalidExpression,
        format!("the semantic query is not supported: {message}"),
        None,
    )
}
