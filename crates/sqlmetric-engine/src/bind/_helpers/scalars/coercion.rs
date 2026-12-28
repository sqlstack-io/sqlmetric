//! PostgreSQL 17's type coercion among the engine's types: which casts it makes implicitly, how it resolves an operator or function call (the documentation's 10.2 and 10.3), and the common type of `CASE`, `COALESCE` and their kin (10.5).

use crate::bind::_helpers::relations::catalog::catalog;
use crate::bind::_helpers::scalars::reg_types::reg_kind;
use crate::bind::main::numeric_math_refusal::numeric_math_refusal;
use crate::bind::models::{Signature, Unbound};
use crate::constants::{
    AGE, AMBIGUOUS_FUNCTION, COMPARISON_OPERATORS, COMPLETE_NUMBER_FORMS, DATATYPE_MISMATCH,
    NUMERIC_MATH_FUNCTIONS, OTHER_TYPE_FORMS, PREFIX_OTHER_TYPE_FORMS, STRING_CATEGORY,
    UNDEFINED_FUNCTION,
};
use crate::errors::EngineError;
use crate::execute::types::ObjectKind;
use crate::values::main::type_facts::type_facts;
use crate::values::models::PgType::{
    self, Bpchar, Char, Date, Float4, Float8, Int2, Int4, Int8, Interval, Name, Numeric, Oid, Text,
    Time, Timestamp, TimestampTz, Unknown, Varchar,
};
use crate::values::models::{Domain, SqlType};

/// Whether PostgreSQL casts `from` to `to` implicitly: the same type, an untyped literal or parameter, a wider number along `int2`, `int4`, `int8`, `numeric`, `float4`, `float8`, a date to a timestamp, a timestamp to a `timestamptz`, a time to an interval, a `name` or `\"char\"` to text, text to a `name`, text to `character varying` and back, `character varying` to a `name`, `character` to and from text and `character varying` and to a `name`, an integer to an `oid`, a reg type to an `oid`, which it reads as one, an integer or an `oid` to a reg type, text or `character varying` to a `regclass`, and an array, an `int2vector` or an `oidvector` to an array whose elements its own cast to implicitly, as PostgreSQL's `find_coercion_pathway` coerces any type with an element type.
pub(crate) fn implicit(from: PgType, to: PgType) -> bool {
    match (from, to) {
        (PgType::Array(from), PgType::Array(to)) => return implicit(*from, *to),
        (PgType::Int2Vector, PgType::Array(to)) => return implicit(Int2, *to),
        (PgType::OidVector, PgType::Array(to)) => return implicit(Oid, *to),
        _ => {}
    }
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
            (Date, Timestamp | TimestampTz)
                | (Timestamp, TimestampTz)
                | (Time, Interval)
                | (Name | Char, Text)
                | (Text, Name | Varchar | Bpchar)
                | (Varchar, Text | Name | Bpchar)
                | (Bpchar, Text | Name | Varchar)
                | (Int2 | Int4 | Int8, Oid)
        )
        || (reg_kind(from).is_some() && to == Oid)
        || match reg_kind(to) {
            Some(kind) => {
                matches!(from, Int2 | Int4 | Int8 | Oid)
                    || (kind == ObjectKind::Relation && matches!(from, Text | Varchar))
            }
            None => false,
        }
}

/// The call `name` resolves to over arguments of `args`, as PostgreSQL resolves it, `binary_operator` telling an untyped argument of a binary operator to be read as the other's type first. A reg type is read as an `oid`, as PostgreSQL's catalog has no operator or function of the engine's over one and casts it implicitly to `oid` alone. An untyped argument the operator rule does not settle, a call with no form over these types, an ambiguous call, or a form the engine does not compute is `Unsupported`, so the statement is refused, but for the `numeric` forms of `NUMERIC_MATH_FUNCTIONS`, refused as `numeric_math_refusal` refuses them.
pub(crate) fn resolve(
    name: &str,
    args: &[PgType],
    binary_operator: bool,
) -> Result<Signature, Unbound> {
    let read: Vec<PgType> = args
        .iter()
        .map(|arg| match reg_kind(*arg) {
            Some(_) => Oid,
            None => *arg,
        })
        .collect();
    let args: &[PgType] = &read;
    let candidates: Vec<(Signature, bool)> = catalog(name)
        .into_iter()
        .filter(|(signature, _)| signature.args.len() == args.len())
        .collect();
    let computed = |chosen: &(Signature, bool)| match chosen.1 {
        true => Ok(chosen.0.clone()),
        false if chosen.0.result == Numeric && NUMERIC_MATH_FUNCTIONS.contains(&name) => {
            Err(Unbound::Refused(numeric_math_refusal(name, args.len())))
        }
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
    if binary_operator
        && args.contains(&Unknown)
        && args.iter().all(|arg| matches!(arg, Unknown | Varchar))
        && COMPARISON_OPERATORS.contains(&name)
    {
        let read: Vec<PgType> = args
            .iter()
            .map(|arg| match arg {
                Unknown => Text,
                other => *other,
            })
            .collect();
        return resolve(name, &read, binary_operator);
    }
    if args.contains(&Unknown)
        && (OTHER_TYPE_FORMS.contains(&name)
            || (args.len() == 1 && PREFIX_OTHER_TYPE_FORMS.contains(&name)))
    {
        return Err(Unbound::Unsupported);
    }
    if name == AGE && args == [Unknown] {
        return Err(Unbound::Refused(EngineError::new(
            AMBIGUOUS_FUNCTION,
            "function age(unknown) is not unique",
        )));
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
            .filter(|(arg, takes)| {
                **arg != Unknown && arg != takes && type_facts(**takes).preferred
            })
            .count()
    });
    match preferred.as_slice() {
        [chosen] => computed(chosen),
        [] => Err(missing_form(name, args, binary_operator)),
        _ if args.contains(&Unknown) => match by_unknown_categories(args, preferred).as_slice() {
            [chosen] => computed(chosen),
            _ => Err(Unbound::Unsupported),
        },
        _ => Err(Unbound::Unsupported),
    }
}

/// Why no form of `name` takes `args`: for a name of `COMPLETE_NUMBER_FORMS`, whose every PostgreSQL 17 form the catalog lists, over number types, PostgreSQL's 42883; else `Unsupported`, as the catalog may lack the form PostgreSQL has.
fn missing_form(name: &str, args: &[PgType], binary_operator: bool) -> Unbound {
    let number = |arg: &PgType| matches!(arg, Int2 | Int4 | Int8 | Float4 | Float8 | Numeric);
    if !COMPLETE_NUMBER_FORMS.contains(&name) || !args.iter().all(number) {
        return Unbound::Unsupported;
    }
    let names: Vec<&str> = args.iter().map(|arg| type_facts(*arg).name).collect();
    let message: String = match (binary_operator, names.as_slice()) {
        (true, [left, right]) => format!("operator does not exist: {left} {name} {right}"),
        _ => format!("function {name}({}) does not exist", names.join(", ")),
    };
    Unbound::Refused(EngineError::new(UNDEFINED_FUNCTION, message))
}

/// The candidates PostgreSQL keeps by its untyped arguments (the documentation's 10.3, steps 4.d and 4.e): at each untyped position, the string category when a candidate takes it, else the one category every candidate takes, and its preferred type when one takes it; then, when that leaves several and every typed argument has one type, the candidates taking that type at the untyped positions.
fn by_unknown_categories<'a>(
    args: &[PgType],
    candidates: Vec<&'a (Signature, bool)>,
) -> Vec<&'a (Signature, bool)> {
    let mut kept: Vec<&'a (Signature, bool)> = candidates;
    for (position, _) in args.iter().enumerate().filter(|(_, arg)| **arg == Unknown) {
        let categories: Vec<char> = kept
            .iter()
            .map(|(signature, _)| type_facts(signature.args[position]).category)
            .collect();
        let category: char = match categories.contains(&STRING_CATEGORY) {
            true => STRING_CATEGORY,
            false if categories.windows(2).all(|pair| pair[0] == pair[1]) => {
                match categories.first() {
                    Some(category) => *category,
                    None => return Vec::new(),
                }
            }
            false => return Vec::new(),
        };
        let in_category: Vec<&'a (Signature, bool)> = kept
            .iter()
            .copied()
            .filter(|(signature, _)| type_facts(signature.args[position]).category == category)
            .collect();
        let preferred: Vec<&'a (Signature, bool)> = in_category
            .iter()
            .copied()
            .filter(|(signature, _)| type_facts(signature.args[position]).preferred)
            .collect();
        kept = match (preferred.is_empty(), in_category.is_empty()) {
            (false, _) => preferred,
            (true, false) => in_category,
            (true, true) => kept,
        };
    }
    let known: Vec<PgType> = args.iter().copied().filter(|arg| *arg != Unknown).collect();
    match (kept.len(), known.first()) {
        (1, _) => kept,
        (_, Some(first)) if known.iter().all(|arg| arg == first) => kept
            .into_iter()
            .filter(|(signature, _)| takes_at_unknowns(args, signature, *first))
            .collect(),
        _ => Vec::new(),
    }
}

/// Whether `signature` takes `known` implicitly at each of `args`' untyped positions.
fn takes_at_unknowns(args: &[PgType], signature: &Signature, known: PgType) -> bool {
    args.iter()
        .zip(&signature.args)
        .filter(|(arg, _)| **arg == Unknown)
        .all(|(_, takes)| implicit(known, *takes))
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

/// The type `CASE`, `COALESCE`, `GREATEST`, `LEAST` or `NULLIF`, named `context`, answers over branches of `types`, as PostgreSQL's `select_common_type` picks it: `text` when every branch is untyped, else the first typed branch's type, moved to a later branch's type that it casts to implicitly but not back, unless it is its category's preferred type; branches of different categories are refused with 42804. The type modifier and an `information_schema` domain are kept when every branch has the same type, modifier and domain, as a domain and its base type are two types to PostgreSQL, so an untyped branch, such as `CASE`'s implicit `ELSE NULL`, drops it; an array of a domain's values, whose type is no domain, is kept when the first typed branch is one and the common type is its type.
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
            domain: None,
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
    let same: bool = types.iter().all(|each| {
        each.pg_type == chosen && each.typmod == types[0].typmod && each.domain == types[0].domain
    });
    let typmod: i32 = match same {
        true => types[0].typmod,
        false => -1,
    };
    let first_typed: Option<&SqlType> = types.iter().find(|each| each.pg_type != Unknown);
    let domain: Option<Domain> = match chosen {
        PgType::Array(_) => first_typed
            .filter(|each| each.pg_type == chosen)
            .and_then(|each| each.domain),
        _ if same => types[0].domain,
        _ => None,
    };
    Ok(SqlType {
        pg_type: chosen,
        typmod,
        domain,
    })
}

/// Whether PostgreSQL casts `from` to `to` when asked to, and the engine computes it: between number types, `boolean` and `integer` both ways, among dates, times and timestamps, an `oid` or a reg type to an `int4` or `int8`, a reg type to an `oid`, anything but to a catalog type from text, a `name`, `character varying`, `character` or an untyped literal, and anything to text, `character varying` or `character`, a float written as the session's `extra_float_digits` asks.
pub(crate) fn castable(from: PgType, to: PgType) -> bool {
    let number =
        |pg_type: PgType| matches!(pg_type, Int2 | Int4 | Int8 | Float4 | Float8 | Numeric);
    if from == to {
        return true;
    }
    if let (PgType::Array(from), PgType::Array(to)) = (from, to) {
        return castable(*from, *to);
    }
    if matches!(to, PgType::Catalog(_)) {
        return false;
    }
    (number(from) && number(to))
        || matches!((from, to), (PgType::Bool, Int4) | (Int4, PgType::Bool))
        || implicit(from, to)
        || matches!(
            (from, to),
            (Timestamp | TimestampTz, Date | Time)
                | (TimestampTz, Timestamp)
                | (Interval, Time)
                | (Oid, Int4 | Int8)
        )
        || (reg_kind(from).is_some() && matches!(to, Oid | Int4 | Int8))
        || matches!(from, PgType::Text | Name | Varchar | Bpchar | Unknown)
        || matches!(to, PgType::Text | Varchar | Bpchar)
}

/// Whether each of `args` converts implicitly to the type in the same place of `takes`.
fn implicitly_takes(args: &[PgType], takes: &[PgType]) -> bool {
    args.iter()
        .zip(takes)
        .all(|(arg, takes)| implicit(*arg, *takes))
}
