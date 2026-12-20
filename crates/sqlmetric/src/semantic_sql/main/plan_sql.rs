//! `plan_sql`: the DuckDB SQL answering a Semantic SQL statement over a semantic view.

use crate::context::types::QueryContext;
use crate::diagnostics::models::Diagnostic;
use crate::ir::models::SemanticProject;
use crate::planner::main::plan_query::plan_query;
use crate::planner::models::{MetricQuery, PlannedQuery};
use crate::semantic_sql::_helpers::query::{in_select_order, invalid, statement_query};
use crate::semantic_sql::_helpers::statement::semantic_statement;
use crate::semantic_sql::models::SemanticStatement;

/// The plan answering `sql`, such as `SELECT order__channel, revenue FROM sales GROUP BY 1`, in its column order.
pub fn plan_sql(
    project: &SemanticProject,
    sql: &str,
    context: &QueryContext,
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    let statement: SemanticStatement =
        semantic_statement(sql).map_err(|message| vec![invalid(message)])?;
    let query: MetricQuery = MetricQuery {
        context: context.clone(),
        ..statement_query(project, &statement).map_err(|diagnostic| vec![diagnostic])?
    };
    let planned: PlannedQuery = plan_query(project, &query)?;
    Ok(in_select_order(planned, &statement.names))
}
