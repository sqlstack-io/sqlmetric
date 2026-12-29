//! The column types of each model's relation, read from the warehouse where the project omits them.

use sqlmetric::ir::models::{Column, SemanticModel, SemanticProject};
use sqlmetric::ir::types::ProjectFormat;

/// Each column of `relation` and its type, as DuckDB describes them; empty when it cannot.
fn described(connection: &duckdb::Connection, relation: &str) -> Vec<Column> {
    let Ok(mut statement) = connection.prepare(&format!("DESCRIBE {relation}")) else {
        return Vec::new();
    };
    statement
        .query_map([], |row| {
            Ok(Column {
                name: row.get(0)?,
                data_type: Some(row.get(1)?),
            })
        })
        .map(|rows| rows.filter_map(Result::ok).collect())
        .unwrap_or_default()
}

/// `column` with its type from `described` when it declares none.
fn typed_column(column: Column, described: &[Column]) -> Column {
    let found: Option<String> = described
        .iter()
        .find(|found| found.name.eq_ignore_ascii_case(&column.name))
        .and_then(|found| found.data_type.clone());
    Column {
        data_type: column.data_type.or(found),
        name: column.name,
    }
}

/// `model` with its undeclared column types, or every column when it declares none, read through `connection`.
fn typed_model(
    mut model: SemanticModel,
    connection: &duckdb::Connection,
    partial: bool,
) -> SemanticModel {
    let complete: bool = model
        .columns
        .as_ref()
        .is_some_and(|columns| columns.iter().all(|column| column.data_type.is_some()));
    if complete && !partial {
        return model;
    }
    let described: Vec<Column> = described(connection, &model.relation);
    model.columns = match model.columns.take() {
        Some(mut declared) => {
            if partial {
                for column in &described {
                    if !declared
                        .iter()
                        .any(|known| known.name.eq_ignore_ascii_case(&column.name))
                    {
                        declared.push(column.clone());
                    }
                }
            }
            Some(
                declared
                    .into_iter()
                    .map(|column| typed_column(column, &described))
                    .collect(),
            )
        }
        None => Some(described).filter(|columns| !columns.is_empty()),
    };
    model
}

/// `project` with the column types it leaves out read from the warehouse behind `connection`, for planning only.
pub(crate) fn with_column_types(
    project: &SemanticProject,
    connection: &duckdb::Connection,
) -> SemanticProject {
    let mut time_spine = project.time_spine.clone();
    if let Some(spine) = &mut time_spine
        && spine.data_type.is_none()
    {
        spine.data_type = described(connection, &spine.relation)
            .into_iter()
            .find(|column| column.name.eq_ignore_ascii_case(&spine.column))
            .and_then(|column| column.data_type);
    }
    SemanticProject {
        time_spine,
        semantic_models: project
            .semantic_models
            .iter()
            .cloned()
            .map(|model| {
                typed_model(
                    model,
                    connection,
                    project.format == ProjectFormat::MetricFlow,
                )
            })
            .collect(),
        ..project.clone()
    }
}
