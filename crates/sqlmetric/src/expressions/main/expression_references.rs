//! `expression_references`: the names an SQL expression reads.

use sqlbabel_syntax::{Expression, ExpressionWalk};

use crate::expressions::_helpers::dotted::dotted_parts;
use crate::expressions::_helpers::readers::parsed_expression;
use crate::expressions::errors::ExpressionError;
use crate::expressions::models::Reference;

/// Every column-like name `sql` reads, in order, with dotted names such as `orders.revenue` whole.
pub fn expression_references(sql: &str) -> Result<Vec<Reference>, ExpressionError> {
    let statement: &Expression = &parsed_expression(sql)?;
    let mut references: Vec<(usize, Reference)> = Vec::new();
    let mut outermost_dot_starts: Vec<usize> = Vec::new();
    for node in statement.dfs() {
        match node {
            Expression::Dot(_) => {
                if let Some((start, parts)) = dotted_parts(node)
                    && !outermost_dot_starts.contains(&start)
                {
                    outermost_dot_starts.push(start);
                    references.push((start, Reference { parts }));
                }
            }
            Expression::Column(column) => {
                let start = column.span.map_or(0, |span| span.start);
                if !outermost_dot_starts.contains(&start) {
                    let mut parts: Vec<String> = column
                        .table
                        .iter()
                        .map(|table| table.name.clone())
                        .collect();
                    parts.push(column.name.name.clone());
                    references.push((start, Reference { parts }));
                }
            }
            _ => {}
        }
    }
    references.sort_by_key(|(start, _)| *start);
    Ok(references
        .into_iter()
        .map(|(_, reference)| reference)
        .collect())
}
