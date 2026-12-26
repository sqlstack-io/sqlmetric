//! The answer of a subquery in an expression, from its rows, as PostgreSQL's `ExecSetParamPlan` and `ExecSubPlan` give it, and of a catalog function the caller computes.

use crate::bind::models::{Bound, Expr, External, Sublink, SublinkKind};
use crate::constants::{CARDINALITY_VIOLATION, FEATURE_NOT_SUPPORTED};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::eval::types::Sublinks;
use crate::values::models::{ArrayValue, PgType, Session, Value};

/// What `sublink` answers over `inputs`: for `EXISTS`, whether its query has a row, reading only the first; for a scalar subquery, its one row's column, NULL for none, refused with 21000 at a second row; for `ANY`, whether its test over the compared value and some row's column is true, NULL when it is NULL for some and true for none, false over no rows; for `ARRAY`, its rows' column as an array, empty over no rows.
fn answered(sublink: &Sublink, inputs: &Inputs, session: &Session) -> Result<Value, EngineError> {
    let Some(sublinks) = inputs.sublinks else {
        return Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "a subquery is computed only while the statement reads its rows",
        ));
    };
    let outer: Vec<Value> = sublink
        .args
        .iter()
        .map(|arg| evaluate(arg, inputs, session))
        .collect::<Result<_, _>>()?;
    match sublink.kind {
        SublinkKind::Exists => Ok(Value::Bool(!sublinks.rows(sublink, &outer, 1)?.is_empty())),
        SublinkKind::Scalar => {
            let rows = sublinks.rows(sublink, &outer, 2)?;
            match rows.as_slice() {
                [] => Ok(Value::Null),
                [row] => Ok(row[0].clone()),
                _ => Err(EngineError::new(
                    CARDINALITY_VIOLATION,
                    "more than one row returned by a subquery used as an expression",
                )),
            }
        }
        SublinkKind::Any => any_answered(sublink, (inputs, session), (sublinks, &outer)),
        SublinkKind::Array => {
            let kept: Vec<Value> = sublinks
                .rows(sublink, &outer, usize::MAX)?
                .iter()
                .map(|row| row[0].clone())
                .collect();
            let stacked: bool = sublink
                .query
                .types
                .first()
                .is_some_and(|sql_type| matches!(sql_type.pg_type, PgType::Array(_)));
            Ok(Value::Array(Box::new(ArrayValue::accumulated(
                kept, stacked,
            )?)))
        }
    }
}

/// What `left = ANY (sublink)` answers over `inputs`: true at the first row its test holds for, NULL when it holds for none and is NULL for some, false otherwise. A subquery reading no column of the query around it has its rows computed whole, after `left`; a correlated one is scanned through `sublinks` with `outer` and stops at the first match, `left` computed at its first row, as PostgreSQL's `ExecScanSubPlan` computes its test for each row.
fn any_answered(
    sublink: &Sublink,
    (inputs, session): (&Inputs, &Session),
    (sublinks, outer): (&dyn Sublinks, &[Value]),
) -> Result<Value, EngineError> {
    let (Some(left), Some(test)) = (&sublink.left, &sublink.test) else {
        return Ok(Value::Null);
    };
    let mut compared_left: Option<Value> = match sublink.args.is_empty() {
        true => Some(evaluate(left, inputs, session)?),
        false => None,
    };
    let (mut found, mut unknown): (bool, bool) = (false, false);
    let mut each = |row: &[Value]| -> Result<bool, EngineError> {
        let left: Value = match &compared_left {
            Some(value) => value.clone(),
            None => evaluate(left, inputs, session)?,
        };
        compared_left = Some(left.clone());
        let pair: [Value; 2] = [left, row[0].clone()];
        let compared: Inputs = Inputs {
            row: &pair,
            ..*inputs
        };
        match evaluate(test, &compared, session)? {
            Value::Bool(true) => found = true,
            Value::Bool(false) => {}
            _ => unknown = true,
        }
        Ok(found)
    };
    match sublink.args.is_empty() {
        true => {
            for row in sublinks.rows(sublink, outer, usize::MAX)?.iter() {
                if each(row)? {
                    break;
                }
            }
        }
        false => sublinks.scan(sublink, outer, &mut each)?,
    }
    Ok(match (found, unknown) {
        (true, _) => Value::Bool(true),
        (false, true) => Value::Null,
        (false, false) => Value::Bool(false),
    })
}

/// What `bound`, a subquery or a catalog function the caller computes, answers over `inputs` in `session`, as `answered` and `called` answer it; NULL for any other expression, which `evaluate` computes itself.
pub(crate) fn computed_apart(
    bound: &Bound,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    match &bound.expr {
        Expr::Sublink(sublink) => answered(sublink, inputs, session),
        Expr::External(function, args) => called(function, args, (inputs, session)),
        _ => Ok(Value::Null),
    }
}

/// What the catalog function `function` answers over `args` evaluated with `inputs` in `session`: NULL without calling it when it is strict and an argument is NULL.
fn called(
    function: &External,
    args: &[Bound],
    (inputs, session): (&Inputs, &Session),
) -> Result<Value, EngineError> {
    let values: Vec<Value> = args
        .iter()
        .map(|arg| evaluate(arg, inputs, session))
        .collect::<Result<_, _>>()?;
    match function.0.strict() && values.contains(&Value::Null) {
        true => Ok(Value::Null),
        false => function.0.call(&values),
    }
}
