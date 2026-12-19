//! Lowering `sqlmetric.toml`'s settings.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{Origin, TimeSpine};
use crate::native::models::TimeSpineEntry;

/// The time spine `entry` declares, or why it is unusable, naming it as `item` of `file`.
pub(crate) fn lower_time_spine(
    entry: TimeSpineEntry,
    (file, item): (&str, &str),
) -> Result<TimeSpine, Diagnostic> {
    let Some(granularity) = parse_granularity(&entry.granularity) else {
        let origin: Origin = Origin {
            file: file.to_owned(),
            item: item.to_owned(),
        };
        return Err(Diagnostic::error(
            DiagnosticCode::InvalidTime,
            format!("unknown time spine granularity \"{}\"", entry.granularity),
            Some(&origin),
        ));
    };
    Ok(TimeSpine {
        relation: entry.relation,
        column: entry.column,
        granularity,
    })
}
