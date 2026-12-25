//! `evaluate`: a bound expression's value, as PostgreSQL 17 computes it once it has folded its constants.

use crate::bind::main::foldable::foldable;
use crate::bind::models::{Bound, Expr};
use crate::constants::FEATURE_NOT_SUPPORTED;
use crate::errors::EngineError;
use crate::eval::_helpers::expressions::calls::computed;
use crate::eval::_helpers::expressions::casts::cast_evaluated;
use crate::eval::_helpers::expressions::choices::{chosen, logical};
use crate::eval::_helpers::expressions::sublinks::computed_apart;
use crate::eval::_helpers::strings::functions::reads_nulls;
use crate::eval::models::Inputs;
use crate::values::models::{Session, Value};

/// The value of `bound` over `inputs`, the statement's parameters and the row it reads. A call computes every argument first and answers NULL for a NULL argument; `AND`, `OR`, `CASE` and `COALESCE` stop at the first value that settles them, as PostgreSQL's constant folding drops the rest; `IN`, `NULLIF`, `GREATEST` and `LEAST` compute every argument.
pub(crate) fn evaluate(
    bound: &Bound,
    inputs: &Inputs,
    session: &Session,
) -> Result<Value, EngineError> {
    match &bound.expr {
        Expr::Constant(value) => Ok(value.clone()),
        Expr::Parameter(index) => Ok(inputs
            .parameters
            .get(*index)
            .cloned()
            .unwrap_or(Value::Null)),
        Expr::Column(index) => Ok(inputs.row.get(*index).cloned().unwrap_or(Value::Null)),
        Expr::Outer(index) => Ok(inputs
            .sublinks
            .and_then(|sublinks| sublinks.outer().get(*index).cloned())
            .unwrap_or(Value::Null)),
        Expr::Cast(input) => cast_evaluated(
            input.sql_type.pg_type,
            evaluate(input, inputs, session)?,
            bound.sql_type,
            session,
        ),
        Expr::Call(op, args) if !reads_nulls(*op) && null_constant(args, inputs, session)? => {
            Ok(Value::Null)
        }
        Expr::Call(op, args) => {
            let values: Vec<Value> = args
                .iter()
                .map(|arg| evaluate(arg, inputs, session))
                .collect::<Result<_, _>>()?;
            if values.contains(&Value::Null) && !reads_nulls(*op) {
                return Ok(Value::Null);
            }
            computed(*op, &values, bound.sql_type.pg_type, session)
        }
        Expr::And(..)
        | Expr::Or(..)
        | Expr::Not(_)
        | Expr::IsNull(..)
        | Expr::IsTruth(..)
        | Expr::InList(..) => logical(bound, inputs, session),
        Expr::Case(..)
        | Expr::Coalesce(_)
        | Expr::NotDistinct(..)
        | Expr::NullIf(_)
        | Expr::Extreme(..)
        | Expr::ArrayCompare(_) => chosen(bound, inputs, session),
        Expr::Sublink(_) | Expr::External(..) => computed_apart(bound, inputs, session),
        Expr::Aggregate(_) => Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "an aggregate call is computed only by its grouped query",
        )),
        Expr::Window(_) => Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            "a window function call is computed only by its window step",
        )),
    }
}

/// Whether `args`, the arguments of a strict call some of which read a row, hold one that folds to NULL, which makes PostgreSQL's `eval_const_expressions` write the call as NULL, so its other arguments are never computed.
fn null_constant(args: &[Bound], inputs: &Inputs, session: &Session) -> Result<bool, EngineError> {
    if args.iter().all(foldable) {
        return Ok(false);
    }
    for arg in args.iter().filter(|arg| foldable(arg)) {
        if evaluate(arg, inputs, session)? == Value::Null {
            return Ok(true);
        }
    }
    Ok(false)
}
