//! `execute`: the rows a prepared statement answers.

use crate::errors::EngineError;
use crate::execute::main::fold_constants::fold_constants;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use crate::execute::_helpers::rows::{SublinkRows, plan_rows};
use crate::execute::models::Prepared;
use crate::values::models::{Session, Value};

/// Each row `prepared` answers with `parameters`, passed to `each` as soon as it is computed, its constants folded first (`fold_constants`), then the rows step by step; no more are computed once `each` answers false. Once `cancelled` is set, from any thread, no step computes another row and the statement fails with 57014, as PostgreSQL's executor stops at its next `CHECK_FOR_INTERRUPTS`. An error ends the rows, after those `each` already took.
pub fn execute(
    prepared: &Prepared,
    parameters: &[Value],
    session: &Session,
    (cancelled, each): (&AtomicBool, &mut dyn FnMut(Vec<Value>) -> bool),
) -> Result<(), EngineError> {
    fold_constants(prepared, parameters, session)?;
    let plan = &prepared.select.query.plan;
    let kept = RefCell::new(HashMap::new());
    let sublinks: SublinkRows = SublinkRows {
        parameters,
        session,
        kept: &kept,
        outer: Vec::new(),
        cancelled,
    };
    for row in plan_rows(plan, parameters, session, &sublinks) {
        if !each(row?) {
            break;
        }
    }
    Ok(())
}
