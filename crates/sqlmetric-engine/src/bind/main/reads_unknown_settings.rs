//! `reads_unknown_settings`: whether a bound statement reads a value that depends on a session setting the engine does not compute with.

use crate::bind::models::{Bound, BoundSelect, Expr, Op};
use crate::values::models::{PgType, Session};

/// Every expression of `bound`, itself first.
fn expressions(bound: &Bound) -> Vec<&Bound> {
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
    std::iter::once(bound)
        .chain(children.into_iter().flat_map(expressions))
        .collect()
}

/// Whether `select` reads a value whose answer depends on a setting of `session` the engine does not compute with: a `timestamptz`, the current date or local time, or `age` from today's midnight, when it does not know the session's time zone, or any date or time when its `DateStyle` or `IntervalStyle` is not ISO or `postgres`.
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
            .flat_map(expressions)
            .any(|bound| {
                unknown(bound.sql_type.pg_type)
                    || (session.time_zone.is_none()
                        && match &bound.expr {
                            Expr::Call(Op::CurrentDate | Op::LocalTimestamp | Op::LocalTime, _) => {
                                true
                            }
                            Expr::Call(Op::Age, args) => args.len() == 1,
                            _ => false,
                        })
            })
}
