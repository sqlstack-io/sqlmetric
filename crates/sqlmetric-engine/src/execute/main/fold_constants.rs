//! `fold_constants`: the part of running a prepared statement PostgreSQL does as it plans it.

use crate::bind::main::reads_unknown_settings::reads_unknown_settings;
use crate::constants::FEATURE_NOT_SUPPORTED;
use crate::errors::EngineError;
use crate::execute::_helpers::folding::fold_all;
use crate::execute::models::Prepared;
use crate::values::models::{Session, Value};

/// Every immutable expression of `prepared` that reads no column, computed with `parameters` in the order PostgreSQL's planner folds them, so an error among them is raised as PostgreSQL raises it, before any row: when a cursor is declared, as well as when a statement runs. Refused with 0A000 when `session`'s settings changed since it was prepared to ones the engine does not compute it with.
pub fn fold_constants(
    prepared: &Prepared,
    parameters: &[Value],
    session: &Session,
) -> Result<(), EngineError> {
    if reads_unknown_settings(&prepared.select, session) {
        return Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "dev cannot answer this prepared statement with the session's current TimeZone, DateStyle or IntervalStyle",
        ));
    }
    fold_all(&prepared.select.folds, parameters, session)
}
