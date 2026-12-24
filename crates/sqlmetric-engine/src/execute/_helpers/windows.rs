//! A window step's rows as PostgreSQL 17's `WindowAgg` node computes them: its input sorted by partition and order, then each window function call computed over each row's partition or frame as `windowfuncs.c` and the aggregates' transition functions compute it.

use crate::bind::models::{
    Aggregate, Bound, Comparison, Exclusion, SortKey, WindowCall, WindowClause, WindowFunction,
};
use crate::constants::{INVALID_ARGUMENT_FOR_NTH_VALUE, INVALID_ARGUMENT_FOR_NTILE};
use crate::errors::EngineError;
use crate::execute::_helpers::aggregates::{Evaluator, State, finished, fresh};
use crate::execute::_helpers::frames::{Offsets, Peers, excluded, frame_offsets, frames, peers};
use crate::execute::_helpers::ordering::{same, sorted};
use crate::values::models::{Session, Value};

/// Whether `call` reads no frame, as the functions PostgreSQL 17's `optimize_window_clauses` gives a frame of its own do: a clause of only these never reads its frame offsets.
fn ranking(call: &WindowCall) -> bool {
    matches!(
        call.function,
        WindowFunction::RowNumber
            | WindowFunction::Rank
            | WindowFunction::DenseRank
            | WindowFunction::PercentRank
            | WindowFunction::CumeDist
            | WindowFunction::Ntile
    )
}

/// Whether `call` reads its row's frame.
fn reads_frame(call: &WindowCall) -> bool {
    matches!(
        call.function,
        WindowFunction::Aggregate(_)
            | WindowFunction::FirstValue
            | WindowFunction::LastValue
            | WindowFunction::NthValue
    )
}

/// The frame offsets of `clause`, computed before it reads a row unless every call it makes reads no frame.
pub(crate) fn clause_offsets(
    clause: &WindowClause,
    over: &Evaluator<'_>,
) -> Result<Option<Offsets>, EngineError> {
    match clause.calls.iter().all(ranking) {
        true => Ok(None),
        false => frame_offsets(&clause.frame, over).map(Some),
    }
}

/// The rows of `input` sorted by `clause`'s partition and then its order, rows equal in both kept in their order, each followed by each call's result.
pub(crate) fn window_rows(
    input: Vec<Vec<Value>>,
    clause: &WindowClause,
    offsets: Option<&Offsets>,
    (over, session): (&Evaluator<'_>, &Session),
) -> Result<Vec<Vec<Value>>, EngineError> {
    let partition: Vec<Comparison> = clause
        .partition
        .iter()
        .map(|key| key.comparison.clone())
        .collect();
    let mut keys: Vec<SortKey> = clause.partition.clone();
    keys.extend(clause.order.iter().cloned());
    let rows: Vec<Vec<Value>> = sorted(input, &keys, session)?;
    let mut answered: Vec<Vec<Value>> = Vec::with_capacity(rows.len());
    let mut start: usize = 0;
    while start < rows.len() {
        let mut end: usize = start + 1;
        while end < rows.len() && same(&partition, &rows[start], &rows[end], session)? {
            end += 1;
        }
        let partition: &[Vec<Value>] = &rows[start..end];
        let peers: Peers = peers(partition, &clause.order, session)?;
        let found = match (offsets, clause.calls.iter().any(reads_frame)) {
            (Some(offsets), true) => Some(frames(
                partition,
                (&peers, &clause.order, session),
                &clause.frame,
                offsets,
            )?),
            _ => None,
        };
        let mut results: Vec<Vec<Value>> = Vec::with_capacity(clause.calls.len());
        for call in &clause.calls {
            let part: Partition = Partition {
                rows: partition,
                peers: &peers,
                frames: found.as_deref().unwrap_or_default(),
                exclusion: clause.frame.exclusion,
            };
            results.push(call_results(call, &part, over, session)?);
        }
        for (index, row) in partition.iter().enumerate() {
            let mut row: Vec<Value> = row.clone();
            row.extend(results.iter().map(|each| each[index].clone()));
            answered.push(row);
        }
        start = end;
    }
    Ok(answered)
}

/// A partition's rows, its peer groups, each row's frame, and the rows its frame excludes.
struct Partition<'a> {
    rows: &'a [Vec<Value>],
    peers: &'a Peers,
    frames: &'a [(usize, usize)],
    exclusion: Exclusion,
}

impl Partition<'_> {
    /// The rows of the frame of the row at `current`, in order, its exclusion left out.
    fn frame(&self, current: usize) -> Vec<usize> {
        let (head, tail): (usize, usize) = self.frames[current];
        (head..tail.max(head))
            .filter(|row| !excluded(self.exclusion, self.peers, *row, current))
            .collect()
    }
}

/// `call`'s result for each row of `partition`.
fn call_results(
    call: &WindowCall,
    partition: &Partition<'_>,
    over: &Evaluator<'_>,
    session: &Session,
) -> Result<Vec<Value>, EngineError> {
    let rows: &[Vec<Value>] = partition.rows;
    let count: usize = rows.len();
    let peers: &Peers = partition.peers;
    let rank = |index: usize| peers.starts[peers.group[index]] as i64 + 1;
    let peer_end = |index: usize| peers.starts[peers.group[index] + 1];
    let to_int = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
    Ok(match &call.function {
        WindowFunction::RowNumber => (0..count)
            .map(|index| Value::Int8(to_int(index) + 1))
            .collect(),
        WindowFunction::Rank => (0..count).map(|index| Value::Int8(rank(index))).collect(),
        WindowFunction::DenseRank => (0..count)
            .map(|index| Value::Int8(to_int(peers.group[index]) + 1))
            .collect(),
        WindowFunction::PercentRank => (0..count)
            .map(|index| match count {
                0 | 1 => Value::Float8(0.0),
                _ => Value::Float8((rank(index) - 1) as f64 / (count - 1) as f64),
            })
            .collect(),
        WindowFunction::CumeDist => (0..count)
            .map(|index| Value::Float8(peer_end(index) as f64 / count as f64))
            .collect(),
        WindowFunction::Ntile => ntile(&call.args[0], rows, over)?,
        WindowFunction::Lag | WindowFunction::Lead => {
            let mut values: Vec<Value> = Vec::with_capacity(count);
            for (index, row) in rows.iter().enumerate() {
                values.push(shifted(call, rows, (index, row), over)?);
            }
            values
        }
        WindowFunction::FirstValue | WindowFunction::LastValue | WindowFunction::NthValue => {
            let mut values: Vec<Value> = Vec::with_capacity(count);
            for (index, row) in rows.iter().enumerate() {
                let frame: Vec<usize> = partition.frame(index);
                let position: Option<usize> = match call.function {
                    WindowFunction::FirstValue => Some(0),
                    WindowFunction::LastValue => frame.len().checked_sub(1),
                    _ => match over(&call.args[1], row)? {
                        Value::Int4(nth) if nth <= 0 => {
                            return Err(EngineError::new(
                                INVALID_ARGUMENT_FOR_NTH_VALUE,
                                "argument of nth_value must be greater than zero",
                            ));
                        }
                        Value::Int4(nth) => Some(usize::try_from(nth - 1).unwrap_or(usize::MAX)),
                        _ => None,
                    },
                };
                values.push(match position.and_then(|at| frame.get(at)) {
                    Some(at) => over(&call.args[0], &rows[*at])?,
                    None => Value::Null,
                });
            }
            values
        }
        WindowFunction::Aggregate(aggregate) => {
            frame_aggregates(aggregate, partition, over, session)?
        }
    })
}

/// `ntile`'s result for each of `rows`, a partition, with the bucket count `argument` reads, as `window_ntile` deals them: NULL for each row before the first whose count is not NULL, which `window_ntile` reads again on the next row; that count refused with 22014 below one; then the partition's rows dealt into buckets from that row on, the leading buckets one row larger when they do not divide evenly.
fn ntile(
    argument: &Bound,
    rows: &[Vec<Value>],
    over: &Evaluator<'_>,
) -> Result<Vec<Value>, EngineError> {
    let count: usize = rows.len();
    let mut values: Vec<Value> = Vec::with_capacity(count);
    let mut buckets: i64 = 0;
    for row in rows {
        match over(argument, row)? {
            Value::Int4(found) if found <= 0 => {
                return Err(EngineError::new(
                    INVALID_ARGUMENT_FOR_NTILE,
                    "argument of ntile must be greater than zero",
                ));
            }
            Value::Int4(found) => {
                buckets = i64::from(found);
                break;
            }
            _ => values.push(Value::Null),
        }
    }
    if buckets == 0 {
        return Ok(values);
    }
    let total: i64 = i64::try_from(count).unwrap_or(i64::MAX);
    let mut boundary: i64 = total / buckets;
    let mut remainder: i64 = 0;
    if boundary <= 0 {
        boundary = 1;
    } else {
        remainder = total % buckets;
        if remainder != 0 {
            boundary += 1;
        }
    }
    let (mut tile, mut in_bucket): (i32, i64) = (1, 0);
    for _ in values.len()..count {
        in_bucket += 1;
        if boundary < in_bucket {
            if remainder != 0 && i64::from(tile) == remainder {
                remainder = 0;
                boundary -= 1;
            }
            tile += 1;
            in_bucket = 1;
        }
        values.push(Value::Int4(tile));
    }
    Ok(values)
}

/// `lag`'s or, when `forward`, `lead`'s result for the row at `index`: its value argument over the row its offset, one by default, moves to, NULL for a NULL offset, else its default, or NULL, past the partition's ends.
fn shifted(
    call: &WindowCall,
    rows: &[Vec<Value>],
    (index, row): (usize, &[Value]),
    over: &Evaluator<'_>,
) -> Result<Value, EngineError> {
    let forward: bool = call.function == WindowFunction::Lead;
    let offset: i64 = match call.args.get(1) {
        Some(offset) => match over(offset, row)? {
            Value::Int4(offset) => i64::from(offset),
            _ => return Ok(Value::Null),
        },
        None => 1,
    };
    let step: i64 = if forward { offset } else { -offset };
    let at: i64 = i64::try_from(index)
        .unwrap_or(i64::MAX)
        .saturating_add(step);
    let target: Option<&Vec<Value>> = match at < 0 {
        true => None,
        false => rows.get(usize::try_from(at).unwrap_or(usize::MAX)),
    };
    match target {
        Some(target) => over(&call.args[0], target),
        None => match call.args.get(2) {
            Some(default) => over(default, row),
            None => Ok(Value::Null),
        },
    }
}

/// `aggregate`'s result over each row's frame of `partition`, its rows read in order: one state carried on while the frame's head stays and its tail grows without exclusions, as PostgreSQL's window aggregation carries it, else a fresh state, as PostgreSQL restarts an aggregate it cannot shrink, both giving the same result.
fn frame_aggregates(
    aggregate: &Aggregate,
    partition: &Partition<'_>,
    over: &Evaluator<'_>,
    session: &Session,
) -> Result<Vec<Value>, EngineError> {
    let mut values: Vec<Value> = Vec::with_capacity(partition.rows.len());
    let mut carried: Option<(State, usize, usize)> = None;
    for current in 0..partition.rows.len() {
        let (head, tail): (usize, usize) = partition.frames[current];
        let tail: usize = tail.max(head);
        let (mut state, from): (State, usize) = match carried.take() {
            Some((state, last_head, last_tail))
                if partition.exclusion == Exclusion::NoOthers
                    && last_head == head
                    && last_tail <= tail =>
            {
                (state, last_tail)
            }
            _ => (fresh(aggregate), head),
        };
        match partition.exclusion {
            Exclusion::NoOthers => {
                for row in &partition.rows[from..tail] {
                    state.read_row(aggregate, row, (over, session))?;
                }
            }
            _ => {
                for row in partition.frame(current) {
                    state.read_row(aggregate, &partition.rows[row], (over, session))?;
                }
            }
        }
        values.push(finished(aggregate, state.clone(), session)?);
        carried = Some((state, head, tail));
    }
    Ok(values)
}
