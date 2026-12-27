//! `reads_unknown_settings`: whether a bound statement reads a value that depends on a session setting the engine does not compute with.

use crate::bind::models::{BoundSelect, Expr, Op};
use crate::values::models::{CatalogType, PgType, Session};

/// Whether `select` reads a value whose answer depends on a setting of `session` the engine does not compute with: a `timestamptz`, the current date or local time or `current_time`, or `age` from today's midnight, when it does not know the session's time zone, or any date or time when its `DateStyle` or `IntervalStyle` is not ISO or `postgres`.
pub(crate) fn reads_unknown_settings(select: &BoundSelect, session: &Session) -> bool {
    let unknown = |pg_type: PgType| match pg_type {
        PgType::TimestampTz => session.time_zone.is_none() || !session.iso_styles,
        PgType::Date | PgType::Time | PgType::Timestamp | PgType::Interval => !session.iso_styles,
        PgType::Catalog(CatalogType::TimeTz) => !session.iso_styles,
        _ => false,
    };
    select.parameters.iter().any(|pg_type| unknown(*pg_type))
        || select
            .query
            .types
            .iter()
            .any(|sql_type| unknown(sql_type.pg_type))
        || select.query.plan.expressions().into_iter().any(|bound| {
            unknown(bound.sql_type.pg_type)
                || (session.time_zone.is_none()
                    && match &bound.expr {
                        Expr::Call(
                            Op::CurrentDate | Op::LocalTimestamp | Op::LocalTime | Op::CurrentTime,
                            _,
                        ) => true,
                        Expr::Call(Op::Age, args) => args.len() == 1,
                        _ => false,
                    })
        })
}
