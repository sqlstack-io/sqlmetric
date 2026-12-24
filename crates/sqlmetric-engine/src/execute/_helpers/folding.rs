//! PostgreSQL's constant folding: before it reads a row, its planner computes every expression that reads no column, so their errors are raised whatever rows the query reads.

use crate::bind::models::{Bound, Expr, Plan};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// Whether `bound` reads no column of a row.
fn constant(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .all(|each| !matches!(each.expr, Expr::Column(_)))
}

/// Computes, as `eval_const_expressions` folds them, the parts of `bound` that read no column: a part that reads none is computed whole; `AND` and `OR` stop at a constant that settles them, `COALESCE` at a constant that is not NULL, and `CASE` drops a branch whose constant condition is not true and stops at one whose is; every other expression folds each of its arguments.
fn fold(bound: &Bound, inputs: &Inputs, session: &Session) -> Result<(), EngineError> {
    if constant(bound) {
        return evaluate(bound, inputs, session).map(|_| ());
    }
    let settles = |part: &Bound, settled: &Value| -> Result<bool, EngineError> {
        match constant(part) {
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
                match constant(arg) {
                    true if evaluate(arg, inputs, session)? != Value::Null => return Ok(()),
                    true => {}
                    false => fold(arg, inputs, session)?,
                }
            }
        }
        Expr::Case(branches, otherwise) => {
            for (condition, result) in branches {
                match constant(condition) {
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

/// Folds every expression of `plan` that reads no column, from the outermost step in: its row limits, its output columns, then its conditions and inputs, as PostgreSQL's planner folds a query's target list before its quals; a sort's or set operation's comparisons read columns only.
pub(crate) fn fold_plan(
    plan: &Plan,
    parameters: &[Value],
    session: &Session,
) -> Result<(), EngineError> {
    let inputs: Inputs = Inputs {
        parameters,
        row: &[],
    };
    let (own, children): (Vec<&Bound>, Vec<&Plan>) = match plan {
        Plan::OneRow | Plan::Table(_) => (Vec::new(), Vec::new()),
        Plan::Values(rows) => (rows.iter().flatten().collect(), Vec::new()),
        Plan::Filter(input, condition) => (vec![condition], vec![&**input]),
        Plan::Project(input, targets) => (targets.iter().collect(), vec![&**input]),
        Plan::Limit(input, offset, count) => (count.iter().chain(offset).collect(), vec![&**input]),
        Plan::Sort(input, _) | Plan::Unique(input, _) => (Vec::new(), vec![&**input]),
        Plan::SetOperation(_, left, right, _) | Plan::Product(left, right) => {
            (Vec::new(), vec![&**left, &**right])
        }
    };
    for bound in own {
        fold(bound, &inputs, session)?;
    }
    for child in children {
        fold_plan(child, parameters, session)?;
    }
    Ok(())
}
