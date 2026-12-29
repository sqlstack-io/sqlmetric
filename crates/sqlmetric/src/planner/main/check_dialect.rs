//! `check_dialect`: availability of warehouse translations.

use crate::diagnostics::models::Diagnostic;
use crate::diagnostics::types::DiagnosticCode;
use crate::planner::types::Dialect;

/// Reject a recognized target that cannot yet write metric queries.
pub fn check_dialect(dialect: Dialect) -> Result<(), Diagnostic> {
    if dialect == Dialect::Clickhouse {
        return Err(Diagnostic::error(
            DiagnosticCode::Untranslatable,
            "ClickHouse support is in progress".to_owned(),
            None,
        ));
    }
    Ok(())
}
