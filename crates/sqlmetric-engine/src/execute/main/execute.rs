//! `execute`: the rows a prepared statement answers.

use crate::bind::main::reads_unknown_settings::reads_unknown_settings;
use crate::constants::FEATURE_NOT_SUPPORTED;
use crate::errors::EngineError;
use crate::execute::_helpers::folding::fold_all;
use std::cell::RefCell;
use std::collections::HashMap;

use crate::execute::_helpers::rows::{SublinkRows, plan_rows};
use crate::execute::models::Prepared;
use crate::values::models::{Session, Value};

/// The rows `prepared` answers with `parameters`, refused with 0A000 when `session`'s settings changed since it was prepared to ones the engine does not compute it with. Every immutable expression that reads no column is computed first, in the order PostgreSQL's planner folds them, then the rows step by step.
pub fn execute(
    prepared: &Prepared,
    parameters: &[Value],
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
    if reads_unknown_settings(&prepared.select, session) {
        return Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "dev cannot answer this prepared statement with the session's current TimeZone, DateStyle or IntervalStyle",
        ));
    }
    let plan = &prepared.select.query.plan;
    fold_all(&prepared.select.folds, parameters, session)?;
    let kept = RefCell::new(HashMap::new());
    let sublinks: SublinkRows = SublinkRows {
        parameters,
        session,
        kept: &kept,
        outer: Vec::new(),
    };
    plan_rows(plan, parameters, session, &sublinks).collect()
}
