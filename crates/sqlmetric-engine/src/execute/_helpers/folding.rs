//! PostgreSQL's constant folding: before it reads a row, its planner computes every immutable expression that reads no column, so their errors are raised whatever rows the query reads.

use crate::bind::models::{Bound, Expr, Fold, Op};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{PgType, Session, Value};

/// Whether `bound` reads no column of a row.
fn constant(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .all(|each| !matches!(each.expr, Expr::Column(_)))
}

/// Computes, as `eval_const_expressions` folds them, the parts of `bound` that read no column and call only immutable functions: a part that reads none is computed whole; `AND` and `OR` stop at a constant that settles them, `COALESCE` at a constant that is not NULL, and `CASE` drops a branch whose constant condition is not true and stops at one whose is; every other expression folds each of its arguments.
fn fold(bound: &Bound, inputs: &Inputs, session: &Session) -> Result<(), EngineError> {
    if foldable(bound) {
        return evaluate(bound, inputs, session).map(|_| ());
    }
    let settles = |part: &Bound, settled: &Value| -> Result<bool, EngineError> {
        match foldable(part) {
            true => Ok(evaluate(part, inputs, session)? == *settled),
            false => fold(part, inputs, session).map(|()| false),
        }
    };
    match &bound.expr {
        Expr::And(left, right) => {
            if !settles(left, &Value::Bool(false))? {
                settles(right, &Value::Bool(false))?;
            }
        }
        Expr::Or(left, right) => {
            if !settles(left, &Value::Bool(true))? {
                settles(right, &Value::Bool(true))?;
            }
        }
        Expr::Coalesce(args) => {
            for arg in args {
                match foldable(arg) {
                    true if evaluate(arg, inputs, session)? != Value::Null => return Ok(()),
                    true => {}
                    false => fold(arg, inputs, session)?,
                }
            }
        }
        Expr::Case(branches, otherwise) => {
            for (condition, result) in branches {
                match foldable(condition) {
                    true => match evaluate(condition, inputs, session)? == Value::Bool(true) {
                        true => return fold(result, inputs, session),
                        false => continue,
                    },
                    false => fold(condition, inputs, session)?,
                }
                fold(result, inputs, session)?;
            }
            if let Some(otherwise) = otherwise {
                fold(otherwise, inputs, session)?;
            }
        }
        _ => {
            for child in bound.children() {
                fold(child, inputs, session)?;
            }
        }
    }
    Ok(())
}

/// Folds `folds` in order, as PostgreSQL's planner folds a query before reading a row: an `AND` list stops at a part that folds to false, as `simplify_and_arguments` stops there.
pub(crate) fn fold_all(
    folds: &[Fold],
    parameters: &[Value],
    session: &Session,
) -> Result<(), EngineError> {
    let inputs: Inputs = Inputs {
        parameters,
        row: &[],
    };
    'folds: for each in folds {
        for quals in &each.excluded_by {
            if proven_empty(quals, &inputs, session)? {
                continue 'folds;
            }
        }
        for bound in &each.exprs {
            if each.conjunction
                && foldable(bound)
                && evaluate(bound, &inputs, session)? == Value::Bool(false)
            {
                break;
            }
            fold(bound, &inputs, session)?;
        }
    }
    Ok(())
}

/// Whether `quals`, a relation's `AND` lists of conditions, leave it a single constant false condition, which `relation_excluded_by_constraints` takes as proof the relation has no rows: in a `WHERE` list a constant false or NULL makes the whole list false, as `canonicalize_qual` reads it, constant trues drop out, and any other condition stays.
fn proven_empty(
    quals: &[Vec<Bound>],
    inputs: &Inputs,
    session: &Session,
) -> Result<bool, EngineError> {
    let (mut forced, mut others): (usize, usize) = (0, 0);
    for list in quals {
        let mut kept: usize = 0;
        let mut false_list: bool = false;
        for bound in list {
            if !foldable(bound) {
                kept += 1;
            } else if evaluate(bound, inputs, session)? != Value::Bool(true) {
                false_list = true;
                break;
            }
        }
        match false_list {
            true => forced += 1,
            false => others += kept,
        }
    }
    Ok(forced == 1 && others == 0)
}

/// Whether PostgreSQL's planner computes `bound` whole: it reads no column and calls only immutable functions.
fn foldable(bound: &Bound) -> bool {
    constant(bound) && bound.descendants().iter().all(|each| immutable(each))
}

/// Whether `bound`'s own step is immutable in PostgreSQL 17, so its planner computes it once its arguments are constants: not a cast reading or writing a date, time, timestamp or interval as text, which depends on `DateStyle` and the time zone, nor one into or out of `timestamptz`, nor a call to a stable or volatile function, such as the current time, `to_char`, `to_date`, `to_timestamp(text, text)`, `make_timestamptz`, `concat`, one-argument `age` and `AT LOCAL`, the fields or truncation of a `timestamptz`, `timestamptz` arithmetic with an interval, and comparisons of a `timestamptz` with a date or `timestamp`.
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
                (PgType::Text | PgType::Name, PgType::Time) => false,
                (PgType::Text | PgType::Name, to) => !temporal_text(to),
                (from, PgType::Text | PgType::Name) => !temporal_text(from),
                (PgType::Date | PgType::Timestamp, PgType::TimestampTz)
                | (PgType::TimestampTz, PgType::Date | PgType::Time | PgType::Timestamp) => false,
                _ => true,
            }
        }
        Expr::Call(op, args) => {
            let types: Vec<PgType> = args.iter().map(|arg| arg.sql_type.pg_type).collect();
            let zoned: bool = types.contains(&PgType::TimestampTz);
            match op {
                Op::Now
                | Op::CurrentDate
                | Op::LocalTimestamp
                | Op::LocalTime
                | Op::StatementTimestamp
                | Op::ClockTimestamp
                | Op::ToChar
                | Op::ToDate
                | Op::ToTimestampText
                | Op::MakeTimestampTz
                | Op::Concat
                | Op::ConcatWs => false,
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
        _ => true,
    }
}
