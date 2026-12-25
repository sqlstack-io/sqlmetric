//! PostgreSQL's constant folding: before it reads a row, its planner computes every immutable expression that reads no column, so their errors are raised whatever rows the query reads.

use crate::bind::main::foldable::foldable;
use crate::bind::models::{Bound, Expr, Fold, Op, Sublink};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::main::strict::strict;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// Computes, as `eval_const_expressions` folds them, the parts of `bound` that read no column and call only immutable functions: a part that reads none is computed whole; `AND` and `OR` stop at a constant that settles them, `COALESCE` at a constant that is not NULL, and `CASE` drops a branch whose constant condition is not true and stops at one whose is; a strict call folds each of its arguments, then drops the subqueries they keep when one folds to NULL, as the call then folds to NULL; every other expression folds each of its arguments. Answers the subqueries the folded expression keeps, in order, for their own queries to be folded after, as `SS_process_sublinks` plans them; one in an `AND` or `OR` a constant settles is dropped with it.
fn fold<'a>(
    bound: &'a Bound,
    (inputs, session): (&Inputs, &Session),
) -> Result<Vec<&'a Sublink>, EngineError> {
    if foldable(bound) {
        return evaluate(bound, inputs, session).map(|_| Vec::new());
    }
    let mut kept: Vec<&Sublink> = Vec::new();
    match &bound.expr {
        Expr::And(left, right) => {
            return settled_pair((left, right), &Value::Bool(false), (inputs, session));
        }
        Expr::Or(left, right) => {
            return settled_pair((left, right), &Value::Bool(true), (inputs, session));
        }
        Expr::Coalesce(args) => {
            for arg in args {
                match foldable(arg) {
                    true if evaluate(arg, inputs, session)? != Value::Null => return Ok(kept),
                    true => {}
                    false => kept.extend(fold(arg, (inputs, session))?),
                }
            }
        }
        Expr::Case(branches, otherwise) => {
            for (condition, result) in branches {
                match foldable(condition) {
                    true if evaluate(condition, inputs, session)? == Value::Bool(true) => {
                        kept.extend(fold(result, (inputs, session))?);
                        return Ok(kept);
                    }
                    true => continue,
                    false => kept.extend(fold(condition, (inputs, session))?),
                }
                kept.extend(fold(result, (inputs, session))?);
            }
            if let Some(otherwise) = otherwise {
                kept.extend(fold(otherwise, (inputs, session))?);
            }
        }
        _ => {
            for child in bound.children() {
                kept.extend(fold(child, (inputs, session))?);
            }
            match &bound.expr {
                Expr::Sublink(sublink) => kept.push(sublink),
                Expr::Call(op, args)
                    if strict(*op)
                        && !matches!(
                            op,
                            Op::GenerateSeries
                                | Op::Unnest
                                | Op::GenerateSubscripts
                                | Op::ExpandArray
                        )
                        && null_argument(args, (inputs, session))? =>
                {
                    kept.clear()
                }
                _ => {}
            }
        }
    }
    Ok(kept)
}

/// Whether one of `args` that reads no row folds to NULL.
fn null_argument(
    args: &[Bound],
    (inputs, session): (&Inputs, &Session),
) -> Result<bool, EngineError> {
    for arg in args.iter().filter(|arg| foldable(arg)) {
        if evaluate(arg, inputs, session)? == Value::Null {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The subqueries `left` then `right`, the operands of an `AND` or `OR` that `settled` settles, keep once folded: the right one is left alone once the left one folds to it, and none is kept once the right one does, since the whole expression folds to that constant.
fn settled_pair<'a>(
    (left, right): (&'a Bound, &'a Bound),
    settled: &Value,
    (inputs, session): (&Inputs, &Session),
) -> Result<Vec<&'a Sublink>, EngineError> {
    let (left_settles, mut kept): (bool, Vec<&Sublink>) =
        settles(left, settled, (inputs, session))?;
    if left_settles {
        return Ok(kept);
    }
    let (right_settles, right_kept): (bool, Vec<&Sublink>) =
        settles(right, settled, (inputs, session))?;
    if right_settles {
        return Ok(Vec::new());
    }
    kept.extend(right_kept);
    Ok(kept)
}

/// Whether `part` folds to `settled`, and the subqueries it keeps when it does not fold whole.
fn settles<'a>(
    part: &'a Bound,
    settled: &Value,
    (inputs, session): (&Inputs, &Session),
) -> Result<(bool, Vec<&'a Sublink>), EngineError> {
    match foldable(part) {
        true => Ok((evaluate(part, inputs, session)? == *settled, Vec::new())),
        false => Ok((false, fold(part, (inputs, session))?)),
    }
}

/// Folds `folds` in order, as PostgreSQL's planner folds a query before reading a row: an `AND` list stops at a part that folds to false, as `simplify_and_arguments` stops there, and then plans none of its subqueries. After each list, the query of each subquery it kept is folded in turn, as `SS_process_sublinks` plans it once its expression is folded.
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
        let mut kept: Vec<&Sublink> = Vec::new();
        for bound in &each.exprs {
            if each.conjunction
                && foldable(bound)
                && evaluate(bound, &inputs, session)? == Value::Bool(false)
            {
                kept.clear();
                break;
            }
            kept.extend(fold(bound, (&inputs, session))?);
        }
        for sublink in kept {
            fold_all(&sublink.query.ordered_folds(), parameters, session)?;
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
