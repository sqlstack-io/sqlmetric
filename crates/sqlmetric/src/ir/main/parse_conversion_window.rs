//! `parse_conversion_window`: the conversion window a phrase names.

use crate::ir::_helpers::counts::count_and_unit;
use crate::ir::models::ConversionWindow;

/// The conversion window a phrase such as `7 days` names, which must be positive.
pub fn parse_conversion_window(phrase: &str) -> Result<ConversionWindow, String> {
    match count_and_unit(phrase) {
        Ok((count, unit)) if count > 0 => Ok(ConversionWindow {
            periods: count.unsigned_abs(),
            unit,
        }),
        Ok((count, _)) => Err(format!(
            "a conversion window needs a positive length, not {count}"
        )),
        Err(problem) => Err(format!("conversion window: {problem}")),
    }
}
