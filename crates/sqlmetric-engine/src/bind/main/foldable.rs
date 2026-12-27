//! `foldable`: whether PostgreSQL's planner computes an expression whole, before it reads a row.

use crate::bind::models::{Bound, Expr, Op};
use crate::values::models::PgType;

/// Whether `bound` reads no column of a row or of the query around it, calls no aggregate or window function, which a query computes over rows, and has no subquery, which PostgreSQL's planner plans apart and never folds.
fn constant(bound: &Bound) -> bool {
    bound.descendants().iter().all(|each| {
        !matches!(
            each.expr,
            Expr::Column(_)
                | Expr::Outer(_)
                | Expr::Aggregate(_)
                | Expr::Sublink(_)
                | Expr::Window(_)
        )
    })
}

/// Whether PostgreSQL's planner computes `bound` whole: it reads no column and calls only immutable functions.
pub(crate) fn foldable(bound: &Bound) -> bool {
    constant(bound) && bound.descendants().iter().all(|each| immutable(each))
}

/// Whether `bound`'s own step is immutable in PostgreSQL 17, so its planner computes it once its arguments are constants: not a cast reading or writing a date, time, timestamp or interval as text, which depends on `DateStyle` and the time zone, nor one into or out of `timestamptz`, nor a call to a catalog function the caller computes, nor to a stable or volatile function, such as the current time, `to_char`, `to_date`, `to_timestamp(text, text)`, `make_timestamptz`, `concat`, one-argument `age` and `AT LOCAL`, the fields or truncation of a `timestamptz`, `timestamptz` arithmetic with an interval, and comparisons of a `timestamptz` with a date or `timestamp`.
fn immutable(bound: &Bound) -> bool {
    match &bound.expr {
        Expr::Cast(input) => {
            let (from, to) = (input.sql_type.pg_type, bound.sql_type.pg_type);
            let temporal_text = |pg_type: PgType| {
                matches!(
                    pg_type,
                    PgType::Date | PgType::Timestamp | PgType::TimestampTz | PgType::Interval
                )
            };
            match (from, to) {
                (PgType::Unknown, _) => true,
                (PgType::Text | PgType::Name | PgType::Varchar | PgType::Bpchar, PgType::Time) => {
                    false
                }
                (PgType::Text | PgType::Name | PgType::Varchar | PgType::Bpchar, to) => {
                    !temporal_text(to)
                }
                (from, PgType::Text | PgType::Name | PgType::Varchar | PgType::Bpchar) => {
                    !temporal_text(from)
                }
                (PgType::Date | PgType::Timestamp, PgType::TimestampTz)
                | (PgType::TimestampTz, PgType::Date | PgType::Time | PgType::Timestamp) => false,
                _ => true,
            }
        }
        Expr::Call(op, args) => {
            let types: Vec<PgType> = args.iter().map(|arg| arg.sql_type.pg_type).collect();
            let zoned: bool = types.contains(&PgType::TimestampTz);
            match op {
                Op::GenerateSeries
                | Op::Unnest
                | Op::GenerateSubscripts
                | Op::ExpandArray
                | Op::Now
                | Op::CurrentDate
                | Op::LocalTimestamp
                | Op::LocalTime
                | Op::CurrentTime
                | Op::StatementTimestamp
                | Op::ClockTimestamp
                | Op::ToChar
                | Op::ToDate
                | Op::ToTimestampText
                | Op::MakeTimestampTz
                | Op::Concat
                | Op::ConcatWs
                | Op::Format => false,
                Op::Age | Op::AtTimeZone => types.len() > 1,
                Op::DateTrunc | Op::DatePart | Op::Extract => !zoned,
                Op::Add | Op::Subtract => !(zoned && types.contains(&PgType::Interval)),
                Op::Equal
                | Op::NotEqual
                | Op::Less
                | Op::LessEqual
                | Op::Greater
                | Op::GreaterEqual => {
                    !(zoned
                        && types
                            .iter()
                            .any(|each| matches!(each, PgType::Date | PgType::Timestamp)))
                }
                Op::QuoteLiteral | Op::QuoteNullable => types
                    .iter()
                    .all(|each| matches!(each, PgType::Text | PgType::Unknown)),
                _ => true,
            }
        }
        Expr::External(..) => false,
        _ => true,
    }
}
