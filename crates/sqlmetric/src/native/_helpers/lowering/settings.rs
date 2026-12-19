//! Lowering `sqlmetric.toml`'s settings.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::ir::main::parse_granularity::parse_granularity;
use crate::ir::models::{Origin, TimeSpine};
use crate::native::constants::PROJECT_FILE;
use crate::native::models::TimeSpineEntry;

/// The time spine `[semantic] time_spine` declares, or why it is unusable.
pub(crate) fn lower_time_spine(entry: TimeSpineEntry) -> Result<TimeSpine, Diagnostic> {
    let Some(granularity) = parse_granularity(&entry.granularity) else {
        let origin: Origin = Origin {
            file: PROJECT_FILE.to_owned(),
            item: "semantic.time_spine".to_owned(),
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
