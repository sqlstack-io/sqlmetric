//! Whether a bound statement reads a type whose values depend on a session setting the engine does not compute with.

use crate::bind::models::{Bound, BoundSelect, Expr};
use crate::values::models::{PgType, Session};

/// Every expression of `bound`, itself first.
fn each(bound: &Bound, visit: &mut dyn FnMut(&Bound)) {
    visit(bound);
    let mut children = |children: &mut dyn Iterator<Item = &Bound>| {
        for child in children {
            each(child, visit);
        }
    };
    match &bound.expr {
        Expr::Constant(_) | Expr::Parameter(_) => {}
        Expr::Cast(input)
        | Expr::Not(input)
        | Expr::IsNull(input, _)
        | Expr::IsTruth(input, ..)
        | Expr::NotDistinct(input, _)
        | Expr::NullIf(input) => children(&mut std::iter::once(&**input)),
        Expr::And(left, right) | Expr::Or(left, right) => {
            children(&mut [&**left, &**right].into_iter())
        }
        Expr::Call(_, args)
        | Expr::InList(args, _)
        | Expr::Coalesce(args)
        | Expr::Extreme(_, args) => children(&mut args.iter()),
        Expr::Case(branches, otherwise) => children(
            &mut branches
                .iter()
                .flat_map(|(condition, result)| [condition, result])
                .chain(otherwise.as_deref()),
        ),
    }
}

/// Whether `select` reads a value whose answer depends on a setting of `session` the engine does not compute with: a `timestamptz` when it does not know the session's time zone, or any date or time when its `DateStyle` or `IntervalStyle` is not ISO or `postgres`.
pub(crate) fn reads_unknown_settings(select: &BoundSelect, session: &Session) -> bool {
    let unknown = |pg_type: PgType| match pg_type {
        PgType::TimestampTz => session.time_zone.is_none() || !session.iso_styles,
        PgType::Date | PgType::Time | PgType::Timestamp | PgType::Interval => !session.iso_styles,
        _ => false,
    };
    let mut found: bool = select.parameters.iter().any(|pg_type| unknown(*pg_type));
    for bound in select.targets.iter().chain(&select.filter) {
        each(bound, &mut |each: &Bound| {
            found |= unknown(each.sql_type.pg_type)
        });
    }
    found
}
