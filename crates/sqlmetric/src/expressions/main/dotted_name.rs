//! `dotted_name`: the parts of a name the parser reads as field access, such as `orders.revenue`.

use sqlbabel_syntax::Expression;

use crate::expressions::_helpers::dotted::dotted_parts;

/// The parts of `expression` when it is a dotted name, such as `["orders", "revenue"]`.
pub fn dotted_name(expression: &Expression) -> Option<Vec<String>> {
    dotted_parts(expression).map(|(_, parts)| parts)
}
