//! Whether a bound statement reads a type whose values depend on a session setting the engine does not compute with.

use crate::bind::models::{Bound, BoundSelect, Expr};
use crate::values::models::{PgType, Session};

/// The type of every expression of `bound`, itself first.
fn types(bound: &Bound) -> Vec<PgType> {
    let children: Vec<&Bound> = match &bound.expr {
        Expr::Constant(_) | Expr::Parameter(_) => Vec::new(),
        Expr::Cast(input)
        | Expr::Not(input)
        | Expr::IsNull(input, _)
        | Expr::IsTruth(input, ..)
        | Expr::NotDistinct(input, _)
        | Expr::NullIf(input) => vec![&**input],
        Expr::And(left, right) | Expr::Or(left, right) => vec![&**left, &**right],
        Expr::Call(_, args)
        | Expr::InList(args, _)
        | Expr::Coalesce(args)
        | Expr::Extreme(_, args) => args.iter().collect(),
        Expr::Case(branches, otherwise) => branches
            .iter()
            .flat_map(|(condition, result)| [condition, result])
            .chain(otherwise.as_deref())
            .collect(),
    };
    std::iter::once(bound.sql_type.pg_type)
        .chain(children.into_iter().flat_map(types))
        .collect()
}

/// Whether `select` reads a value whose answer depends on a setting of `session` the engine does not compute with: a `timestamptz` when it does not know the session's time zone, or any date or time when its `DateStyle` or `IntervalStyle` is not ISO or `postgres`.
pub(crate) fn reads_unknown_settings(select: &BoundSelect, session: &Session) -> bool {
    let unknown = |pg_type: PgType| match pg_type {
        PgType::TimestampTz => session.time_zone.is_none() || !session.iso_styles,
        PgType::Date | PgType::Time | PgType::Timestamp | PgType::Interval => !session.iso_styles,
        _ => false,
    };
    select.parameters.iter().any(|pg_type| unknown(*pg_type))
        || select
            .targets
            .iter()
            .chain(&select.filter)
            .flat_map(types)
            .any(unknown)
}
