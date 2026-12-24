//! The answer of a subquery in an expression, from its rows, as PostgreSQL's `ExecSetParamPlan` and `ExecSubPlan` give it.

use crate::bind::models::{Sublink, SublinkKind};
use crate::constants::{CARDINALITY_VIOLATION, FEATURE_NOT_SUPPORTED};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// What `sublink` answers over `inputs`: for `EXISTS`, whether its query has a row, reading only the first; for a scalar subquery, its one row's column, NULL for none, refused with 21000 at a second row; for `ANY`, whether its test over the compared value and some row's column is true, NULL when it is NULL for some and true for none, false over no rows.
pub(crate) fn answered(
    sublink: &Sublink,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    let Some(sublinks) = inputs.sublinks else {
        return Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "a subquery is computed only while the statement reads its rows",
        ));
    };
    match sublink.kind {
        SublinkKind::Exists => Ok(Value::Bool(!sublinks.rows(sublink, 1)?.is_empty())),
        SublinkKind::Scalar => {
            let rows = sublinks.rows(sublink, 2)?;
            match rows.as_slice() {
                [] => Ok(Value::Null),
                [row] => Ok(row[0].clone()),
                _ => Err(EngineError::new(
                    CARDINALITY_VIOLATION,
                    "more than one row returned by a subquery used as an expression",
                )),
            }
        }
        SublinkKind::Any => {
            let (Some(left), Some(test)) = (&sublink.left, &sublink.test) else {
                return Ok(Value::Null);
            };
            let left: Value = evaluate(left, inputs, session)?;
            let rows = sublinks.rows(sublink, usize::MAX)?;
            let mut unknown: bool = false;
            for row in rows.iter() {
                let pair: [Value; 2] = [left.clone(), row[0].clone()];
                let compared: Inputs = Inputs {
                    row: &pair,
                    ..*inputs
                };
                match evaluate(test, &compared, session)? {
                    Value::Bool(true) => return Ok(Value::Bool(true)),
                    Value::Bool(false) => {}
                    _ => unknown = true,
                }
            }
            Ok(match unknown {
                true => Value::Null,
                false => Value::Bool(false),
            })
        }
    }
}
