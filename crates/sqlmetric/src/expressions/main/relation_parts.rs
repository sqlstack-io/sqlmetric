//! `relation_parts`: decode a quoted source name without splitting quoted dots.

use sqlbabel_syntax::Expression;

use crate::expressions::_helpers::readers::parsed_expression;
use crate::expressions::main::dotted_name::dotted_name;

/// The logical components of a single relation name.
pub(crate) fn relation_parts(sql: &str) -> Option<Vec<String>> {
    let Ok(Expression::Select(select)) = parsed_expression(sql) else {
        return None;
    };
    dotted_name(select.expressions.first()?)
}
