//! `execute`: the rows a prepared statement answers.

use crate::bind::main::reads_unknown_settings::reads_unknown_settings;
use crate::constants::FEATURE_NOT_SUPPORTED;
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::execute::models::Prepared;
use crate::values::models::{Session, Value};

/// The rows `prepared` answers with `parameters`, refused with 0A000 when `session`'s settings changed since it was prepared to ones the engine does not compute it with: its one row, or none when its `WHERE` condition is not true. Every column is computed before the condition, as PostgreSQL folds a statement's columns before its condition, so a column's error is raised whatever the condition.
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
    let row: Vec<Value> = prepared
        .select
        .targets
        .iter()
        .map(|target| evaluate(target, parameters, session))
        .collect::<Result<_, _>>()?;
    let kept: bool = match &prepared.select.filter {
        Some(filter) => evaluate(filter, parameters, session)? == Value::Bool(true),
        None => true,
    };
    Ok(match kept {
        true => vec![row],
        false => Vec::new(),
    })
}
