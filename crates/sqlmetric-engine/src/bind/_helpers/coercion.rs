//! PostgreSQL 17's type coercion among the engine's types: which casts it makes implicitly, how it resolves an operator or function call (the documentation's 10.2 and 10.3), and the common type of `CASE`, `COALESCE` and their kin (10.5).

use crate::bind::_helpers::catalog::catalog;
use crate::bind::models::{Signature, Unbound};
use crate::constants::DATATYPE_MISMATCH;
use crate::errors::EngineError;
use crate::values::main::type_facts::type_facts;
use crate::values::models::PgType::{
    self, Date, Float4, Float8, Int2, Int4, Int8, Interval, Numeric, Time, Timestamp, TimestampTz,
    Unknown,
};
use crate::values::models::SqlType;

/// Whether PostgreSQL casts `from` to `to` implicitly: the same type, an untyped literal or parameter, a wider number along `int2`, `int4`, `int8`, `numeric`, `float4`, `float8`, a date to a timestamp, a timestamp to a `timestamptz`, or a time to an interval.
pub(crate) fn implicit(from: PgType, to: PgType) -> bool {
    let rank = |pg_type: PgType| {
        [Int2, Int4, Int8, Numeric, Float4, Float8]
            .iter()
            .position(|each| *each == pg_type)
    };
    from == to
        || from == Unknown
        || matches!((rank(from), rank(to)), (Some(from), Some(to)) if from < to)
        || matches!(
            (from, to),
            (Date, Timestamp | TimestampTz) | (Timestamp, TimestampTz) | (Time, Interval)
        )
}

/// The call `name` resolves to over arguments of `args`, as PostgreSQL resolves it, `binary_operator` telling an untyped argument of a binary operator to be read as the other's type first. An untyped argument the operator rule does not settle, a call with no form over these types, an ambiguous call, or a form the engine does not compute is `Unsupported`, so the statement falls back.
pub(crate) fn resolve(
    name: &str,
    args: &[PgType],
    binary_operator: bool,
) -> Result<Signature, Unbound> {
    let candidates: Vec<(Signature, bool)> = catalog(name)
        .into_iter()
        .filter(|(signature, _)| signature.args.len() == args.len())
        .collect();
    let computed = |chosen: &(Signature, bool)| match chosen.1 {
        true => Ok(chosen.0.clone()),
        false => Err(Unbound::Unsupported),
    };
    let assumed: Vec<PgType> = match (binary_operator, args) {
        (true, [Unknown, other]) | (true, [other, Unknown]) if *other != Unknown => {
            vec![*other, *other]
        }
        _ => args.to_vec(),
    };
    if let Some(exact) = candidates
        .iter()
        .find(|(signature, _)| signature.args == assumed)
    {
        return computed(exact);
    }
    if args.contains(&Unknown) {
        return Err(Unbound::Unsupported);
    }
    let viable: Vec<&(Signature, bool)> = candidates
        .iter()
        .filter(|(signature, _)| implicitly_takes(args, &signature.args))
        .collect();
    let exact: Vec<&(Signature, bool)> = most(viable, &|signature| {
        args.iter()
            .zip(&signature.args)
            .filter(|(arg, takes)| arg == takes)
            .count()
    });
    let preferred: Vec<&(Signature, bool)> = most(exact, &|signature| {
        args.iter()
            .zip(&signature.args)
            .filter(|(arg, takes)| arg != takes && type_facts(**takes).preferred)
            .count()
    });
    match preferred.as_slice() {
        [chosen] => computed(chosen),
        _ => Err(Unbound::Unsupported),
    }
}

/// The candidates of `kept` scoring highest by `score`.
fn most<'a>(
    kept: Vec<&'a (Signature, bool)>,
    score: &dyn Fn(&Signature) -> usize,
) -> Vec<&'a (Signature, bool)> {
    let best: usize = kept
        .iter()
        .map(|(signature, _)| score(signature))
        .max()
        .unwrap_or(0);
    kept.into_iter()
        .filter(|(signature, _)| score(signature) == best)
        .collect()
}

/// The type `CASE`, `COALESCE`, `GREATEST`, `LEAST` or `NULLIF`, named `context`, answers over branches of `types`, as PostgreSQL's `select_common_type` picks it: `text` when every branch is untyped, else the first typed branch's type, moved to a later branch's type that it casts to implicitly but not back, unless it is its category's preferred type; branches of different categories are refused with 42804. The type modifier is kept when every branch has the same type and modifier.
pub(crate) fn common_type(types: &[SqlType], context: &str) -> Result<SqlType, Unbound> {
    let known: Vec<PgType> = types
        .iter()
        .map(|each| each.pg_type)
        .filter(|each| *each != Unknown)
        .collect();
    let Some(first) = known.first() else {
        return Ok(SqlType {
            pg_type: PgType::Text,
            typmod: -1,
        });
    };
    let mut chosen: PgType = *first;
    for &next in &known[1..] {
        let (chosen_facts, next_facts) = (type_facts(chosen), type_facts(next));
        if next == chosen {
            continue;
        }
        if chosen_facts.category != next_facts.category {
            return Err(Unbound::Refused(EngineError::new(
                DATATYPE_MISMATCH,
                format!(
                    "{context} types {} and {} cannot be matched",
                    chosen_facts.name, next_facts.name
                ),
            )));
        }
        if !chosen_facts.preferred && implicit(chosen, next) && !implicit(next, chosen) {
            chosen = next;
        }
    }
    let typmod: i32 = match types
        .iter()
        .all(|each| each.pg_type == chosen && each.typmod == types[0].typmod)
    {
        true => types[0].typmod,
        false => -1,
    };
    Ok(SqlType {
        pg_type: chosen,
        typmod,
    })
}

/// Whether PostgreSQL casts `from` to `to` when asked to, and the engine computes it: between number types, `boolean` and `integer` both ways, among dates, times and timestamps, anything from text or an untyped literal, and anything but a float to text, whose text depends on the session.
pub(crate) fn castable(from: PgType, to: PgType) -> bool {
    let number =
        |pg_type: PgType| matches!(pg_type, Int2 | Int4 | Int8 | Float4 | Float8 | Numeric);
    from == to
        || (number(from) && number(to))
        || matches!((from, to), (PgType::Bool, Int4) | (Int4, PgType::Bool))
        || implicit(from, to)
        || matches!(
            (from, to),
            (Timestamp | TimestampTz, Date | Time) | (TimestampTz, Timestamp) | (Interval, Time)
        )
        || matches!(from, PgType::Text | Unknown)
        || (to == PgType::Text && !matches!(from, Float4 | Float8))
}

/// Whether each of `args` converts implicitly to the type in the same place of `takes`.
fn implicitly_takes(args: &[PgType], takes: &[PgType]) -> bool {
    args.iter()
        .zip(takes)
        .all(|(arg, takes)| implicit(*arg, *takes))
}
