//! Ordering and limiting a planned query's rows.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::models::OrderKey;
use crate::planner::models::PlannedQuery;

/// `planned` with its rows ordered by `order_by`, then by every other column so ties come out the same each time, and cut to `limit` rows; unchanged when both are empty. Refused when a key names a column the query does not select.
pub(crate) fn ordered(
    planned: PlannedQuery,
    (order_by, limit): (&[OrderKey], Option<u64>),
) -> Result<PlannedQuery, Vec<Diagnostic>> {
    if order_by.is_empty() && limit.is_none() {
        return Ok(planned);
    }
    let mut refused: Vec<Diagnostic> = Vec::new();
    for key in order_by {
        if !planned.columns.contains(&key.name) {
            refused.push(Diagnostic::error(
                DiagnosticCode::InvalidExpression,
                format!(
                    "the query orders by {}, which it does not select; order by a metric or dimension it selects: {}",
                    key.name,
                    planned.columns.join(", ")
                ),
                None,
            ));
        }
    }
    if !refused.is_empty() {
        return Err(refused);
    }
    let mut terms: Vec<String> = Vec::new();
    for key in order_by {
        let direction: &str = if key.descending { " DESC" } else { "" };
        terms.push(format!("{}{direction}", quoted(&key.name)));
    }
    for column in &planned.columns {
        if !order_by.iter().any(|key| &key.name == column) {
            terms.push(quoted(column));
        }
    }
    let limited: String = limit.map_or_else(String::new, |limit| format!("\nLIMIT {limit}"));
    Ok(PlannedQuery {
        sql: format!(
            "SELECT *\nFROM (\n{}\n) AS ordered\nORDER BY {}{limited}",
            planned.sql,
            terms.join(", ")
        ),
        order_by: order_by.to_vec(),
        ..planned
    })
}

/// `name` as a quoted SQL identifier.
fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}
