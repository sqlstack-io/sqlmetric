//! Dotted names, which the parser reads as field access on a column.

use sqlbabel_syntax::Expression;

use crate::expressions::_helpers::readers::parsed_expression;

/// The logical components of a relation, preserving quoted dots and escaped quotes.
pub(crate) fn relation_parts(sql: &str) -> Option<Vec<String>> {
    let Expression::Select(select) = parsed_expression(sql).ok()? else {
        return None;
    };
    dotted_parts(select.expressions.first()?).map(|(_, parts)| parts)
}

/// The start and parts of a dotted name such as `marts.orders.revenue`.
pub(crate) fn dotted_parts(expression: &Expression) -> Option<(usize, Vec<String>)> {
    let mut fields: Vec<String> = Vec::new();
    let mut current = expression;
    while let Expression::Dot(dot) = current {
        fields.push(dot.field.name.clone());
        current = &dot.this;
    }
    let Expression::Column(column) = current else {
        return None;
    };
    let start = column.span.map_or(0, |span| span.start);
    let mut parts: Vec<String> = column
        .table
        .iter()
        .map(|table| table.name.clone())
        .collect();
    parts.push(column.name.name.clone());
    parts.extend(fields.into_iter().rev());
    Some((start, parts))
}
