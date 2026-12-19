//! Dotted names, which the parser reads as field access on a column.

use sqlbabel_syntax::Expression;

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
