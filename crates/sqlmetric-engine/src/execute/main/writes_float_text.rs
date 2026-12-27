//! `writes_float_text`: whether a prepared query writes a float as text.

use crate::execute::_helpers::float_text::plan_writes;
use crate::execute::models::Prepared;

/// Whether `prepared` writes a `real` or `double precision`, or an array of them, as text: by a cast to text, `character varying` or `character`, `||` among them, or through `concat`, `concat_ws`, `format` or `array_to_string`, in its own steps or its subqueries'. Its digits follow `extra_float_digits` as it stands when PostgreSQL computes the row, which a caller computing rows ahead of reading them, as a cursor does, cannot know.
pub fn writes_float_text(prepared: &Prepared) -> bool {
    plan_writes(&prepared.select.query.plan)
}
