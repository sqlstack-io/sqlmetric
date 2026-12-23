//! `evaluate`: a bound expression's value, as PostgreSQL 17 computes it once it has folded its constants.

use crate::bind::models::{Bound, Expr};
use crate::errors::EngineError;
use crate::eval::_helpers::calls::computed;
use crate::eval::_helpers::casts::cast_value;
use crate::eval::_helpers::choices::{chosen, logical};
use crate::values::models::Value;

/// The value of `bound` with the statement's `parameters`. A call computes every argument first and answers NULL for a NULL argument; `AND`, `OR`, `CASE` and `COALESCE` stop at the first value that settles them, as PostgreSQL's constant folding drops the rest; `IN`, `NULLIF`, `GREATEST` and `LEAST` compute every argument.
pub(crate) fn evaluate(bound: &Bound, parameters: &[Value]) -> Result<Value, EngineError> {
    match &bound.expr {
        Expr::Constant(value) => Ok(value.clone()),
        Expr::Parameter(index) => Ok(parameters.get(*index).cloned().unwrap_or(Value::Null)),
        Expr::Cast(input) => cast_value(evaluate(input, parameters)?, bound.sql_type),
        Expr::Call(op, args) => {
            let values: Vec<Value> = args
                .iter()
                .map(|arg| evaluate(arg, parameters))
                .collect::<Result<_, _>>()?;
            match values.contains(&Value::Null) {
                true => Ok(Value::Null),
                false => computed(*op, &values, bound.sql_type.pg_type),
            }
        }
        Expr::And(..)
        | Expr::Or(..)
        | Expr::Not(_)
        | Expr::IsNull(..)
        | Expr::IsTruth(..)
        | Expr::InList(..) => logical(bound, parameters),
        Expr::Case(..)
        | Expr::Coalesce(_)
        | Expr::NotDistinct(..)
        | Expr::NullIf(_)
        | Expr::Extreme(..) => chosen(bound, parameters),
    }
}
