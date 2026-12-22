//! A query from Python as the planner's metric query, and the dialect it is written in.

use sqlmetric::context::models::{ContextValue, QueryFilter};
use sqlmetric::context::types::{FilterOp, QueryContext};
use sqlmetric::diagnostics::models::Diagnostic;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::planner::models::MetricQuery;
use sqlmetric::planner::types::Dialect;

use crate::bindings::constants::DIALECTS;
use crate::bindings::models::{FilterRequest, QueryRequest, ValueRequest};

/// `request` as a metric query: each SQL condition read as the command line's `--where` reads it, and each structured filter written with its values as literals; or why one cannot be, as SM003.
pub(crate) fn metric_query(request: QueryRequest) -> Result<MetricQuery, Diagnostic> {
    let filters: Vec<String> = request
        .filters
        .into_iter()
        .map(condition)
        .collect::<Result<Vec<String>, Diagnostic>>()?;
    let context: QueryContext = request
        .context
        .into_iter()
        .map(|(key, value): (String, ValueRequest)| (key, context_value(value)))
        .collect();
    Ok(MetricQuery {
        view: request.view,
        metrics: request.metrics,
        group_by: request.group_by,
        filters,
        start_time: request.start_time,
        end_time: request.end_time,
        context,
    })
}

/// The dialect named `name`, such as `databricks`; SM013 for one sqlmetric does not write.
pub(crate) fn dialect(name: &str) -> Result<Dialect, Diagnostic> {
    DIALECTS
        .iter()
        .find(|(written, _)| written.eq_ignore_ascii_case(name))
        .map(|(_, dialect)| *dialect)
        .ok_or_else(|| {
            Diagnostic::error(
                DiagnosticCode::Untranslatable,
                format!("\"{name}\" is not a dialect sqlmetric writes; use duckdb, bigquery or databricks"),
                None,
            )
        })
}

/// One entry of `where` as a condition.
fn condition(filter: FilterRequest) -> Result<String, Diagnostic> {
    match filter {
        FilterRequest::Sql { sql } => sqlmetric::translate_where(&sql).map_err(invalid),
        FilterRequest::Structured {
            dimension,
            op,
            values,
        } => {
            let op: FilterOp = FilterOp::from_name(&op).ok_or_else(|| {
                invalid(format!(
                    "\"{op}\" is not a filter operator; use =, !=, <, <=, >, >=, in, not in, between, is null or is not null"
                ))
            })?;
            let filter: QueryFilter = QueryFilter {
                dimension,
                op,
                values: values.into_iter().map(context_value).collect(),
            };
            sqlmetric::filter_condition(&filter).map_err(|error| invalid(error.to_string()))
        }
    }
}

/// A value from Python as a context value of its type.
fn context_value(value: ValueRequest) -> ContextValue {
    match value {
        ValueRequest::Text(text) => ContextValue::Text(text),
        ValueRequest::Integer(number) => ContextValue::Integer(number),
        ValueRequest::Decimal(digits) => ContextValue::Decimal(digits),
        ValueRequest::Boolean(flag) => ContextValue::Boolean(flag),
    }
}

/// SM003 saying why a filter cannot be read.
fn invalid(message: String) -> Diagnostic {
    Diagnostic::error(DiagnosticCode::InvalidExpression, message, None)
}
