//! `execute`: the rows a prepared statement answers.

use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::execute::models::Prepared;
use crate::values::models::{Session, Value};

/// The rows `prepared` answers with `parameters`: its one row, or none when its `WHERE` condition is not true. Every column is computed before the condition, as PostgreSQL folds a statement's columns before its condition, so a column's error is raised whatever the condition.
pub fn execute(
    prepared: &Prepared,
    parameters: &[Value],
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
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
