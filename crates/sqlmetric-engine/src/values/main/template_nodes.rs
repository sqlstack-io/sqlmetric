//! `template_nodes`: a date and time template, such as `YYYY-MM-DD`, read into its patterns and literal characters as PostgreSQL 17's `parse_format` reads it for `to_char`, `to_date` and `to_timestamp`.

use crate::values::_helpers::temporal::template_input::template_input;
use crate::values::models::Node;

/// `template`'s patterns and literal characters.
pub(crate) fn template_nodes(template: &str) -> Vec<Node> {
    template_input(template)
}
