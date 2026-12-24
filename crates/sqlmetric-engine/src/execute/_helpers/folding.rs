//! PostgreSQL's constant folding: before it reads a row, its planner computes every immutable expression that reads no column, so their errors are raised whatever rows the query reads.

use crate::bind::main::foldable::foldable;
use crate::bind::models::{Bound, Expr, Fold};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// Computes, as `eval_const_expressions` folds them, the parts of `bound` that read no column and call only immutable functions: a part that reads none is computed whole; `AND` and `OR` stop at a constant that settles them, `COALESCE` at a constant that is not NULL, and `CASE` drops a branch whose constant condition is not true and stops at one whose is; every other expression folds each of its arguments.
fn fold(bound: &Bound, inputs: &Inputs, session: &Session) -> Result<(), EngineError> {
    if foldable(bound) {
        return evaluate(bound, inputs, session).map(|_| ());
    }
    let settles = |part: &Bound, settled: &Value| -> Result<bool, EngineError> {
        match foldable(part) {
            true => Ok(evaluate(part, inputs, session)? == *settled),
            false => fold(part, inputs, session).map(|()| false),
        }
    };
    match &bound.expr {
        Expr::And(left, right) => {
            if !settles(left, &Value::Bool(false))? {
                settles(right, &Value::Bool(false))?;
            }
        }
        Expr::Or(left, right) => {
            if !settles(left, &Value::Bool(true))? {
                settles(right, &Value::Bool(true))?;
            }
        }
        Expr::Coalesce(args) => {
            for arg in args {
                match foldable(arg) {
                    true if evaluate(arg, inputs, session)? != Value::Null => return Ok(()),
                    true => {}
                    false => fold(arg, inputs, session)?,
                }
            }
        }
        Expr::Case(branches, otherwise) => {
            for (condition, result) in branches {
                match foldable(condition) {
                    true => match evaluate(condition, inputs, session)? == Value::Bool(true) {
                        true => return fold(result, inputs, session),
                        false => continue,
                    },
                    false => fold(condition, inputs, session)?,
                }
                fold(result, inputs, session)?;
            }
            if let Some(otherwise) = otherwise {
                fold(otherwise, inputs, session)?;
            }
        }
        _ => {
            for child in bound.children() {
                fold(child, inputs, session)?;
            }
        }
    }
    Ok(())
}

/// Folds `folds` in order, as PostgreSQL's planner folds a query before reading a row: an `AND` list stops at a part that folds to false, as `simplify_and_arguments` stops there.
pub(crate) fn fold_all(
    folds: &[Fold],
    parameters: &[Value],
    session: &Session,
) -> Result<(), EngineError> {
    let inputs: Inputs = Inputs {
        parameters,
        row: &[],
        sublinks: None,
    };
    'folds: for each in folds {
        for quals in &each.excluded_by {
            if proven_empty(quals, &inputs, session)? {
                continue 'folds;
            }
        }
        for bound in &each.exprs {
            if each.conjunction
                && foldable(bound)
                && evaluate(bound, &inputs, session)? == Value::Bool(false)
            {
                break;
            }
            fold(bound, &inputs, session)?;
        }
    }
    Ok(())
}

/// Whether `quals`, a relation's `AND` lists of conditions, hold a constant false or NULL condition once folded, which `relation_excluded_by_constraints` takes as proof the relation has no rows: in a `WHERE` list a constant false or NULL makes the whole list false, as `canonicalize_qual` reads it.
fn proven_empty(
    quals: &[Vec<Bound>],
    inputs: &Inputs,
    session: &Session,
) -> Result<bool, EngineError> {
    for list in quals {
        for bound in list {
            if foldable(bound) && evaluate(bound, inputs, session)? != Value::Bool(true) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}
