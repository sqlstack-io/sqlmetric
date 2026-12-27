//! Plans that write a float as text, whose digits follow the session's `extra_float_digits`.

use crate::bind::models::{Bound, Expr, Op, Plan};
use crate::values::models::PgType;

/// Whether some step of `plan` writes a float as text.
pub(crate) fn plan_writes(plan: &Plan) -> bool {
    let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    own.into_iter().flat_map(Bound::descendants).any(writes) || inputs.into_iter().any(plan_writes)
}

/// Whether `bound`, not counting the expressions it computes from, writes a float as text, or is a subquery that does.
fn writes(bound: &Bound) -> bool {
    match &bound.expr {
        Expr::Cast(input) => {
            matches!(
                bound
                    .sql_type
                    .pg_type
                    .element_type()
                    .unwrap_or(bound.sql_type.pg_type),
                PgType::Text | PgType::Varchar | PgType::Bpchar
            ) && floats(input.sql_type.pg_type)
        }
        Expr::Call(Op::Concat | Op::ConcatWs | Op::Format | Op::ArrayToString, args) => {
            args.iter().any(|arg: &Bound| floats(arg.sql_type.pg_type))
        }
        Expr::Sublink(sublink) => plan_writes(&sublink.query.plan),
        _ => false,
    }
}

/// Whether `pg_type` is a float, or an array of floats.
fn floats(pg_type: PgType) -> bool {
    matches!(
        pg_type.element_type().unwrap_or(pg_type),
        PgType::Float4 | PgType::Float8
    )
}
