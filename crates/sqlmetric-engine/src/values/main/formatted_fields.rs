//! `formatted_fields`: date and time text read with a template, as `to_date` and `to_timestamp` read it.

use crate::errors::EngineError;
use crate::values::_helpers::temporal::formatted_input::{formatted_input, template_read};
use crate::values::models::ReadFields;

/// `text` read with `template`; none when the engine leaves the template to the fallback.
pub(crate) fn formatted_fields(
    text: &str,
    template: &str,
) -> Option<Result<ReadFields, EngineError>> {
    template_read(template).then(|| formatted_input(text, template))
}
