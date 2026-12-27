//! The expressions `evaluate` computes by their arguments' truth or by choosing among them.

use std::cmp::Ordering;

use crate::bind::models::{Bound, Expr};
use crate::constants::INTERNAL_ERROR;
use crate::errors::EngineError;
use crate::eval::_helpers::expressions::arrays::array_compared;
use crate::eval::_helpers::expressions::calls::{computed, typed_compare};
use crate::eval::_helpers::expressions::casts::cast_evaluated;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{PgType, Session, SqlType, Value};

/// The value of a logical `bound`: `AND`, `OR`, `NOT`, `IS [NOT] NULL`, `IS [NOT] TRUE` and its kin, and `IN`, in three-valued logic.
pub(crate) fn logical(
    bound: &Bound,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    let truth = |bound: &Bound| -> Result<Option<bool>, EngineError> {
        Ok(match evaluate(bound, inputs, session)? {
            Value::Bool(value) => Some(value),
            _ => None,
        })
    };
    let boolean = |value: Option<bool>| value.map_or(Value::Null, Value::Bool);
    match &bound.expr {
        Expr::And(left, right) => match truth(left)? {
            Some(false) => Ok(Value::Bool(false)),
            left => Ok(match (left, truth(right)?) {
                (_, Some(false)) => Value::Bool(false),
                (Some(true), Some(true)) => Value::Bool(true),
                _ => Value::Null,
            }),
        },
        Expr::Or(left, right) => match truth(left)? {
            Some(true) => Ok(Value::Bool(true)),
            left => Ok(match (left, truth(right)?) {
                (_, Some(true)) => Value::Bool(true),
                (Some(false), Some(false)) => Value::Bool(false),
                _ => Value::Null,
            }),
        },
        Expr::Not(input) => Ok(boolean(truth(input)?.map(|value| !value))),
        Expr::IsNull(input, negated) => Ok(Value::Bool(null_test(
            &evaluate(input, inputs, session)?,
            *negated,
        ))),
        Expr::IsTruth(input, wanted, negated) => {
            let value: Option<bool> = truth(input)?;
            Ok(Value::Bool((value == *wanted) != *negated))
        }
        Expr::InList(comparisons, negated) => {
            let found: Vec<Option<bool>> =
                comparisons.iter().map(truth).collect::<Result<_, _>>()?;
            let any: Option<bool> = match () {
                () if found.contains(&Some(true)) => Some(true),
                () if found.contains(&None) => None,
                () => Some(false),
            };
            Ok(boolean(any.map(|any| any != *negated)))
        }
        _ => Err(unrouted()),
    }
}

/// The value of a `bound` that chooses among its arguments: `CASE`, `COALESCE`, `IS [NOT] DISTINCT FROM`, `NULLIF`, `GREATEST`, `LEAST`, and `op ANY` and `op ALL` over an array.
pub(crate) fn chosen(
    bound: &Bound,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    let truth = |bound: &Bound| -> Result<Option<bool>, EngineError> {
        Ok(match evaluate(bound, inputs, session)? {
            Value::Bool(value) => Some(value),
            _ => None,
        })
    };
    match &bound.expr {
        Expr::ArrayCompare(compare) => array_compared(compare, inputs, session),
        Expr::Case(whens, otherwise) => {
            for (condition, result) in whens {
                if truth(condition)? == Some(true) {
                    return evaluate(result, inputs, session);
                }
            }
            otherwise.as_ref().map_or(Ok(Value::Null), |otherwise| {
                evaluate(otherwise, inputs, session)
            })
        }
        Expr::Coalesce(args) => {
            for arg in args {
                let value: Value = evaluate(arg, inputs, session)?;
                if value != Value::Null {
                    return Ok(value);
                }
            }
            Ok(Value::Null)
        }
        Expr::NotDistinct(equal, negated) => {
            let Expr::Call(op, args) = &equal.expr else {
                return Ok(Value::Null);
            };
            let values: Vec<Value> = args
                .iter()
                .map(|arg| evaluate(arg, inputs, session))
                .collect::<Result<_, _>>()?;
            let same: bool = match (&values[0], &values[1]) {
                (Value::Null, Value::Null) => true,
                (Value::Null, _) | (_, Value::Null) => false,
                _ => computed(*op, &values, equal.sql_type.pg_type, session)? == Value::Bool(true),
            };
            Ok(Value::Bool(same != *negated))
        }
        Expr::NullIf(equal) => {
            let Expr::Call(op, args) = &equal.expr else {
                return Ok(Value::Null);
            };
            let (first, compared): (&Bound, Option<SqlType>) = match &args[0].expr {
                Expr::Cast(input)
                    if bound.sql_type.pg_type == PgType::Bpchar
                        && input.sql_type.pg_type == PgType::Bpchar =>
                {
                    (input, Some(args[0].sql_type))
                }
                _ => (&args[0], None),
            };
            let kept: Value = evaluate(first, inputs, session)?;
            let mut values: Vec<Value> = vec![match compared {
                Some(target) => cast_evaluated(PgType::Bpchar, kept.clone(), target, session)?,
                None => kept.clone(),
            }];
            values.push(evaluate(&args[1], inputs, session)?);
            let equal: bool = !values.contains(&Value::Null)
                && computed(*op, &values, equal.sql_type.pg_type, session)? == Value::Bool(true);
            Ok(match equal {
                true => Value::Null,
                false => kept,
            })
        }
        Expr::Extreme(greatest, args) => {
            let values: Vec<Value> = args
                .iter()
                .map(|arg| evaluate(arg, inputs, session))
                .collect::<Result<_, _>>()?;
            let wanted: Ordering = match greatest {
                true => Ordering::Greater,
                false => Ordering::Less,
            };
            Ok(values
                .into_iter()
                .filter(|value| *value != Value::Null)
                .reduce(|best, value| {
                    match typed_compare(&value, &best, args[0].sql_type.pg_type) == wanted {
                        true => value,
                        false => best,
                    }
                })
                .unwrap_or(Value::Null))
        }
        _ => Err(unrouted()),
    }
}

/// The error for an expression routed to a helper that does not compute it, which `evaluate`'s exhaustive routing rules out.
fn unrouted() -> EngineError {
    EngineError::new(
        INTERNAL_ERROR,
        "the engine routed an expression to the wrong evaluator",
    )
}

/// `value IS NULL`, or `IS NOT NULL` when `negated`, as PostgreSQL tests a row: a record is NULL when each of its fields is, and NOT NULL when none is, a nested record counting as a value; any other value is NULL only when it is NULL.
fn null_test(value: &Value, negated: bool) -> bool {
    match (value, negated) {
        (Value::Record(fields), false) => fields.iter().all(|field| *field == Value::Null),
        (Value::Record(fields), true) => fields.iter().all(|field| *field != Value::Null),
        (value, negated) => (*value == Value::Null) != negated,
    }
}
