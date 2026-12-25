//! Grouping rows and computing aggregates over each group as PostgreSQL 17's `Agg` node and the transition and final functions of `pg_aggregate` compute them.

use std::cmp::Ordering;

use num_bigint::BigInt;

use crate::bind::models::{Aggregate, AggregateFunction, Bound, Comparison, SortKey};
use crate::constants::{FLOAT_ONE, FLOAT_ZERO, NUMERIC_VALUE_OUT_OF_RANGE};
use crate::errors::EngineError;
use crate::eval::main::exact_aggregate::exact_aggregate;
use crate::eval::models::ExactSums;
use crate::execute::_helpers::ordering::{by_keys, compared, grouping_keys, same, sorted};
use crate::values::models::{ArrayValue, Numeric, PgType, Session, Value};

/// What computes an expression over a row.
pub(crate) type Evaluator<'a> = dyn Fn(&Bound, &[Value]) -> Result<Value, EngineError> + 'a;

/// What an aggregate has read so far of one group.
#[derive(Clone, Debug)]
pub(crate) enum State {
    /// `count`: the rows read.
    Count(i64),
    /// `sum` and `avg` of `smallint` and `integer`, as `int4_avg_accum` keeps them: the values read and their `bigint` sum.
    Integers { count: i64, sum: i64 },
    /// `sum` and `avg` of `bigint` and `numeric`, and the variances and deviations of the integers and `numeric`, as `NumericAggState` keeps them.
    Exact(ExactSums),
    /// `sum` of `real`, added in single precision as `float4pl` adds.
    Reals(Option<f32>),
    /// `sum` of `double precision`, as `float8pl` adds.
    Doubles(Option<f64>),
    /// `avg`, the variances and the deviations of the floats, as `float8_accum` keeps them: N, Sx and Sxx of Youngs and Cramer's method.
    Moments { n: f64, sx: f64, sxx: f64 },
    /// `min` and `max`: the value kept.
    Extreme(Option<Value>),
    /// `bool_and` and `bool_or`.
    Truth(Option<bool>),
    /// `bit_and` and `bit_or`.
    Bits(Option<i64>),
    /// `string_agg`: the text joined so far.
    Joined(Option<String>),
    /// `array_agg`: the values read, NULLs kept.
    Collected(Vec<Value>),
    /// The argument rows of an aggregate with `DISTINCT` or `ORDER BY`, kept for sorting once the group ends: its arguments, then its `ORDER BY` expressions.
    Sorting(Vec<Vec<Value>>, Box<State>),
}

/// The state `aggregate` starts each group with.
pub(crate) fn fresh(aggregate: &Aggregate) -> State {
    let input: PgType = aggregate
        .args
        .first()
        .map_or(PgType::Int8, |arg| arg.sql_type.pg_type);
    let state: State = match (aggregate.function, input) {
        (AggregateFunction::CountRows | AggregateFunction::Count, _) => State::Count(0),
        (AggregateFunction::Sum | AggregateFunction::Avg, PgType::Int2 | PgType::Int4) => {
            State::Integers { count: 0, sum: 0 }
        }
        (AggregateFunction::Sum, PgType::Float4) => State::Reals(None),
        (AggregateFunction::Sum, PgType::Float8) => State::Doubles(None),
        (_, PgType::Float4 | PgType::Float8)
            if !matches!(
                aggregate.function,
                AggregateFunction::Min | AggregateFunction::Max
            ) =>
        {
            State::Moments {
                n: FLOAT_ZERO,
                sx: FLOAT_ZERO,
                sxx: FLOAT_ZERO,
            }
        }
        (AggregateFunction::Min | AggregateFunction::Max, _) => State::Extreme(None),
        (AggregateFunction::BoolAnd | AggregateFunction::BoolOr, _) => State::Truth(None),
        (AggregateFunction::BitAnd | AggregateFunction::BitOr, _) => State::Bits(None),
        (AggregateFunction::StringAgg, _) => State::Joined(None),
        (AggregateFunction::ArrayAgg, _) => State::Collected(Vec::new()),
        _ => State::Exact(ExactSums::default()),
    };
    match aggregate.order.is_empty() {
        true => state,
        false => State::Sorting(Vec::new(), Box::new(state)),
    }
}

/// `input`'s rows sorted by `keys`, the expressions PostgreSQL 17 presorts an aggregation's input by, each row's keys computed as it comes, as PostgreSQL's sort computes them before any aggregate reads the rows; rows with equal keys keep their order.
pub(crate) fn presorted(
    input: impl Iterator<Item = Result<Vec<Value>, EngineError>>,
    keys: &[(Bound, SortKey)],
    over: &Evaluator<'_>,
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
    let mut keyed: Vec<Vec<Value>> = Vec::new();
    for row in input {
        let row: Vec<Value> = row?;
        let mut values: Vec<Value> = Vec::with_capacity(keys.len() + row.len());
        for (expr, _) in keys {
            values.push(over(expr, &row)?);
        }
        values.extend(row);
        keyed.push(values);
    }
    let sort: Vec<SortKey> = keys
        .iter()
        .enumerate()
        .map(|(column, (_, key))| SortKey {
            comparison: Comparison {
                column,
                ..key.comparison.clone()
            },
            ..key.clone()
        })
        .collect();
    let sorted: Vec<Vec<Value>> = sorted(keyed, &sort, session)?;
    Ok(sorted
        .into_iter()
        .map(|mut row| row.split_off(keys.len()))
        .collect())
}

/// A group: the values of its grouping expressions, and what each aggregate has read of its rows.
pub(crate) type Group = (Vec<Value>, Vec<State>);

/// The groups of the rows of `input` by the values of `groups`, equal by `comparisons`, each with what `aggregates` read of its rows, in the order of their values; with no grouping expressions, one group even over no rows. Each row is read as it comes, its grouping values computed and then each aggregate's `FILTER`, arguments and transition, so the first error is the one PostgreSQL raises reading the rows in the same order. `finished_group` then computes each group's row, as PostgreSQL finishes one group before the next.
pub(crate) fn grouped_rows(
    input: impl Iterator<Item = Result<Vec<Value>, EngineError>>,
    (groups, comparisons, aggregates): (&[Bound], &[Comparison], &[Aggregate]),
    over: &Evaluator<'_>,
    session: &Session,
) -> Result<Vec<Group>, EngineError> {
    let keys = grouping_keys(comparisons);
    let mut found: Vec<Group> = Vec::new();
    if groups.is_empty() {
        found.push((Vec::new(), aggregates.iter().map(fresh).collect()));
    }
    for row in input {
        let row: Vec<Value> = row?;
        let mut key: Vec<Value> = Vec::with_capacity(groups.len());
        for group in groups {
            key.push(over(group, &row)?);
        }
        let at: usize = match search(&found, &key, &keys, session)? {
            Ok(at) => at,
            Err(at) => {
                found.insert(at, (key, aggregates.iter().map(fresh).collect()));
                at
            }
        };
        for (aggregate, state) in aggregates.iter().zip(&mut found[at].1) {
            state.read_row(aggregate, &row, (over, session))?;
        }
    }
    Ok(found)
}

/// A group's row: the values of its grouping expressions, then each of `aggregates`' results.
pub(crate) fn finished_group(
    (mut values, states): Group,
    aggregates: &[Aggregate],
    session: &Session,
) -> Result<Vec<Value>, EngineError> {
    for (aggregate, state) in aggregates.iter().zip(states) {
        values.push(finished(aggregate, state, session)?);
    }
    Ok(values)
}

/// Where `key` is among `found`'s groups, sorted by `keys`: its index, or the index it goes in.
fn search(
    found: &[Group],
    key: &[Value],
    keys: &[crate::bind::models::SortKey],
    session: &Session,
) -> Result<Result<usize, usize>, EngineError> {
    let (mut low, mut high): (usize, usize) = (0, found.len());
    while low < high {
        let middle: usize = low + (high - low) / 2;
        match by_keys(keys, &found[middle].0, key, session)? {
            Ordering::Less => low = middle + 1,
            Ordering::Greater => high = middle,
            Ordering::Equal => return Ok(Ok(middle)),
        }
    }
    Ok(Err(low))
}

impl State {
    /// One row read by `aggregate`: skipped unless its `FILTER` holds, then its arguments computed and kept for sorting, or read at once.
    pub(crate) fn read_row(
        &mut self,
        aggregate: &Aggregate,
        row: &[Value],
        (over, session): (&Evaluator<'_>, &Session),
    ) -> Result<(), EngineError> {
        if let Some(filter) = &aggregate.filter
            && over(filter, row)? != Value::Bool(true)
        {
            return Ok(());
        }
        let mut args: Vec<Value> = Vec::with_capacity(aggregate.args.len());
        for arg in aggregate.args.iter().chain(&aggregate.order_exprs) {
            args.push(over(arg, row)?);
        }
        match self {
            State::Sorting(kept, _) => {
                kept.push(args);
                Ok(())
            }
            state => state.transition(aggregate, &args, session),
        }
    }

    /// `args`, one row's arguments, added to `state` as `aggregate`'s transition function adds them; a row with a NULL argument is skipped, as a strict transition function skips it, except `string_agg`'s delimiter, which counts as empty, and `array_agg`'s value, which it keeps.
    fn transition(
        &mut self,
        aggregate: &Aggregate,
        args: &[Value],
        session: &Session,
    ) -> Result<(), EngineError> {
        if aggregate.function == AggregateFunction::CountRows {
            if let State::Count(count) = self {
                *count += 1;
            }
            return Ok(());
        }
        let read: &[Value] = &args[..aggregate.args.len()];
        let strict: &[Value] = match aggregate.function {
            AggregateFunction::StringAgg => &read[..1],
            AggregateFunction::ArrayAgg => &[],
            _ => read,
        };
        if strict.contains(&Value::Null) {
            return Ok(());
        }
        let value: &Value = &read[0];
        match self {
            State::Count(count) => *count += 1,
            State::Integers { count, sum } => {
                *count += 1;
                *sum = sum.wrapping_add(integer(value));
            }
            State::Exact(sums) => match exact(value) {
                Ok((digits, places)) => {
                    let ten: BigInt = BigInt::from(10);
                    if places > sums.scale {
                        sums.sum *= ten.pow(places - sums.scale);
                        sums.squares *= ten.pow(2 * (places - sums.scale));
                        sums.scale = places;
                    }
                    sums.sum += &digits * ten.pow(sums.scale - places);
                    sums.squares += &digits * &digits * ten.pow(2 * (sums.scale - places));
                    sums.count += 1;
                }
                Err(special) => sums.specials[special] += 1,
            },
            State::Reals(sum) => {
                let Value::Float4(value) = value else {
                    return Ok(());
                };
                *sum = Some(match *sum {
                    None => *value,
                    Some(total) => {
                        let added: f32 = total + value;
                        if added.is_infinite() && !total.is_infinite() && !value.is_infinite() {
                            return Err(float_overflow());
                        }
                        added
                    }
                });
            }
            State::Doubles(sum) => {
                let Value::Float8(value) = value else {
                    return Ok(());
                };
                *sum = Some(match *sum {
                    None => *value,
                    Some(total) => {
                        let added: f64 = total + value;
                        if added.is_infinite() && !total.is_infinite() && !value.is_infinite() {
                            return Err(float_overflow());
                        }
                        added
                    }
                });
            }
            State::Moments { n, sx, sxx } => {
                let value: f64 = match value {
                    Value::Float4(value) => f64::from(*value),
                    Value::Float8(value) => *value,
                    _ => return Ok(()),
                };
                let before: (f64, f64) = (*n, *sx);
                *n += FLOAT_ONE;
                *sx += value;
                if before.0 > FLOAT_ZERO {
                    let tmp: f64 = value * *n - *sx;
                    *sxx += tmp * tmp / (*n * before.0);
                    if sx.is_infinite() || sxx.is_infinite() {
                        if !before.1.is_infinite() && !value.is_infinite() {
                            return Err(float_overflow());
                        }
                        *sxx = f64::NAN;
                    }
                } else if value.is_nan() || value.is_infinite() {
                    *sxx = f64::NAN;
                }
            }
            State::Extreme(kept) => {
                let replaced: bool = match kept {
                    None => true,
                    Some(old) => {
                        let ordering: Ordering = compared(
                            &aggregate.comparisons[0],
                            std::slice::from_ref(old),
                            std::slice::from_ref(value),
                            session,
                        )?;
                        match aggregate.function {
                            AggregateFunction::Min => ordering != Ordering::Less,
                            _ => ordering != Ordering::Greater,
                        }
                    }
                };
                if replaced {
                    *kept = Some(value.clone());
                }
            }
            State::Truth(kept) => {
                let Value::Bool(value) = value else {
                    return Ok(());
                };
                *kept = Some(match (*kept, aggregate.function) {
                    (None, _) => *value,
                    (Some(old), AggregateFunction::BoolAnd) => old && *value,
                    (Some(old), _) => old || *value,
                });
            }
            State::Bits(kept) => {
                let value: i64 = integer(value);
                *kept = Some(match (*kept, aggregate.function) {
                    (None, _) => value,
                    (Some(old), AggregateFunction::BitAnd) => old & value,
                    (Some(old), _) => old | value,
                });
            }
            State::Joined(kept) => {
                let Value::Text(value) = value else {
                    return Ok(());
                };
                match kept {
                    None => *kept = Some(value.clone()),
                    Some(text) => {
                        if let Value::Text(delimiter) = &read[1] {
                            text.push_str(delimiter);
                        }
                        text.push_str(value);
                    }
                }
            }
            State::Collected(kept) => {
                if let Some(PgType::Array(_)) =
                    aggregate.args.first().map(|arg| arg.sql_type.pg_type)
                {
                    ArrayValue::stacks_after(kept.first(), value)?;
                }
                kept.push(value.clone());
            }
            State::Sorting(..) => {}
        }
        Ok(())
    }
}

/// PostgreSQL's `float_overflow_error`, which a float sum or its moments raise when adding finite values overflows.
fn float_overflow() -> EngineError {
    EngineError::new(NUMERIC_VALUE_OUT_OF_RANGE, "value out of range: overflow")
}

/// An integer value as an `i64`.
fn integer(value: &Value) -> i64 {
    match value {
        Value::Int2(value) => i64::from(*value),
        Value::Int4(value) => i64::from(*value),
        Value::Int8(value) => *value,
        _ => 0,
    }
}

/// An integer or `numeric` value's digits and scale; for NaN, an infinity or -infinity, the index of its kind.
fn exact(value: &Value) -> Result<(BigInt, u32), usize> {
    match value {
        Value::Numeric(Numeric::Finite { digits, scale }) => Ok((digits.clone(), *scale)),
        Value::Numeric(Numeric::NaN) => Err(0),
        Value::Numeric(Numeric::PositiveInfinity) => Err(1),
        Value::Numeric(Numeric::NegativeInfinity) => Err(2),
        other => Ok((BigInt::from(integer(other)), 0)),
    }
}

/// `aggregate`'s result from `state`, as its final function computes it: kept rows sorted by its `ORDER BY`, each distinct argument list once with `DISTINCT`, then read.
pub(crate) fn finished(
    aggregate: &Aggregate,
    state: State,
    session: &Session,
) -> Result<Value, EngineError> {
    let state: State = match state {
        State::Sorting(kept, inner) => {
            let mut state: State = *inner;
            let kept: Vec<Vec<Value>> = sorted(kept, &aggregate.order, session)?;
            let mut last: Option<&Vec<Value>> = None;
            for args in &kept {
                if aggregate.distinct {
                    if let Some(last) = last
                        && same(&aggregate.comparisons, last, args, session)?
                    {
                        continue;
                    }
                    last = Some(args);
                }
                state.transition(aggregate, args, session)?;
            }
            state
        }
        state => state,
    };
    let input: PgType = aggregate
        .args
        .first()
        .map_or(PgType::Int8, |arg| arg.sql_type.pg_type);
    Ok(match state {
        State::Count(count) => Value::Int8(count),
        State::Integers { count: 0, .. } => Value::Null,
        State::Integers { count, sum } => match aggregate.function {
            AggregateFunction::Sum => Value::Int8(sum),
            _ => exact_aggregate(
                AggregateFunction::Avg,
                ExactSums {
                    count,
                    sum: BigInt::from(sum),
                    ..ExactSums::default()
                },
            )?,
        },
        State::Exact(sums) => exact_aggregate(aggregate.function, sums)?,
        State::Reals(sum) => sum.map_or(Value::Null, Value::Float4),
        State::Doubles(sum) => sum.map_or(Value::Null, Value::Float8),
        State::Moments { n, sx, sxx } => moments_result(aggregate.function, n, sx, sxx),
        State::Extreme(kept) => kept.unwrap_or(Value::Null),
        State::Truth(kept) => kept.map_or(Value::Null, Value::Bool),
        State::Bits(None) | State::Joined(None) => Value::Null,
        State::Bits(Some(bits)) => match input {
            PgType::Int2 => Value::Int2(i16::try_from(bits).unwrap_or_default()),
            PgType::Int4 => Value::Int4(i32::try_from(bits).unwrap_or_default()),
            _ => Value::Int8(bits),
        },
        State::Joined(Some(text)) => Value::Text(text),
        State::Collected(kept) if kept.is_empty() => Value::Null,
        State::Collected(kept) => Value::Array(Box::new(ArrayValue::accumulated(
            kept,
            matches!(input, PgType::Array(_)),
        )?)),
        State::Sorting(..) => Value::Null,
    })
}

/// The result of a float average, variance or deviation, as `float8_avg` and its siblings compute it from N, Sx and Sxx: NULL over no values, or for a sample over one.
fn moments_result(function: AggregateFunction, n: f64, sx: f64, sxx: f64) -> Value {
    let sample: bool = matches!(
        function,
        AggregateFunction::VarSamp | AggregateFunction::StddevSamp
    );
    if n == FLOAT_ZERO || (sample && n <= FLOAT_ONE) {
        return Value::Null;
    }
    let divisor: f64 = match sample {
        true => n - FLOAT_ONE,
        false => n,
    };
    Value::Float8(match function {
        AggregateFunction::Avg => sx / n,
        AggregateFunction::VarSamp | AggregateFunction::VarPop => sxx / divisor,
        _ => (sxx / divisor).sqrt(),
    })
}
