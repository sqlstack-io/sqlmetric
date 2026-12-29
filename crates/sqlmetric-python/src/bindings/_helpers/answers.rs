//! A project's answers to Python: compiled queries and exports, each refused when the project has errors.

use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::Severity;
use sqlmetric::planner::models::{DialectSql, MetricQuery, PlannedExport, PlannedQuery};
use sqlmetric::planner::types::{Dialect, Planning};
use sqlmetric::project::models::LoadedProject;

use crate::bindings::_helpers::queries::{dialect, metric_query};
use crate::bindings::models::{CompiledAnswer, ExportAnswer, QueryRequest};

/// `request` compiled over `loaded` to the dialect named `dialect_name`, or every diagnostic saying why it cannot be: the project's errors first, as the command line refuses a query of a broken project.
pub(crate) fn compiled(
    loaded: &LoadedProject,
    request: QueryRequest,
    dialect_name: &str,
) -> Result<CompiledAnswer, Vec<Diagnostic>> {
    usable(loaded)?;
    let dialect: Dialect = dialect(dialect_name).map_err(|diagnostic| vec![diagnostic])?;
    let query: MetricQuery = metric_query(request).map_err(|diagnostic| vec![diagnostic])?;
    let planned: PlannedQuery = Planning::from(dialect).plan_query(&loaded.project, &query)?;
    let written: DialectSql =
        sqlmetric::to_dialect(&planned, dialect).map_err(|diagnostic| vec![diagnostic])?;
    Ok(CompiledAnswer {
        dialect: dialect_name.to_ascii_lowercase(),
        output_mapping: written.output_mapping,
        sql: written.sql,
        setup: written.setup,
        columns: planned.columns,
        metric_columns: planned.metrics,
    })
}

/// The export of `view` over `loaded`, its query written in the dialect named `dialect_name`, or every diagnostic saying why it cannot be.
pub(crate) fn exported(
    loaded: &LoadedProject,
    view: &str,
    dialect_name: &str,
) -> Result<ExportAnswer, Vec<Diagnostic>> {
    usable(loaded)?;
    let dialect: Dialect = dialect(dialect_name).map_err(|diagnostic| vec![diagnostic])?;
    let planned: PlannedExport = Planning::from(dialect).plan_export(&loaded.project, view)?;
    let written: DialectSql =
        sqlmetric::to_dialect(&planned.query, dialect).map_err(|diagnostic| vec![diagnostic])?;
    let statements: Vec<String> = match dialect {
        Dialect::Duckdb => planned.statements,
        _ => Vec::new(),
    };
    Ok(ExportAnswer {
        view: planned.view,
        relation: planned.relation,
        materialized: planned.materialized,
        dialect: dialect_name.to_ascii_lowercase(),
        output_mapping: written.output_mapping,
        sql: written.sql,
        setup: written.setup,
        columns: planned.query.columns,
        metric_columns: planned.query.metrics,
        statements,
    })
}

/// Fails with the project's diagnostics when any is an error.
fn usable(loaded: &LoadedProject) -> Result<(), Vec<Diagnostic>> {
    let diagnostics: Vec<Diagnostic> = sqlmetric::project_diagnostics(loaded);
    match diagnostics
        .iter()
        .any(|diagnostic: &Diagnostic| diagnostic.severity == Severity::Error)
    {
        true => Err(diagnostics),
        false => Ok(()),
    }
}
