//! A window step's rows as PostgreSQL 17's `WindowAgg` node computes them: its input sorted by partition and order, then each window function call computed over each row's partition or frame as `windowfuncs.c` and the aggregates' transition functions compute it.

use crate::bind::models::{
    Aggregate, Bound, Comparison, Exclusion, FrameKind, SortKey, WindowCall, WindowClause,
    WindowFunction,
};
use crate::constants::{
    FEATURE_NOT_SUPPORTED, INVALID_ARGUMENT_FOR_NTH_VALUE, INVALID_ARGUMENT_FOR_NTILE,
    UNANSWERED_STATEMENT,
};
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

/// A call's result for one row, or the error computing it raised.
type RowResult = Result<Value, EngineError>;

/// Whether which rows `clause`'s calls read for a row depends only on its peer group, not on its place among its peers: each call an aggregate over a frame counted in values or peer groups that excludes nothing, or a ranking function reading no argument.
fn order_free(clause: &WindowClause) -> bool {
    let framed: bool =
        clause.frame.kind != FrameKind::Rows && clause.frame.exclusion == Exclusion::NoOthers;
    clause.calls.iter().all(|call| match call.function {
        WindowFunction::Aggregate(_) => framed,
        WindowFunction::Ntile => false,
        _ => ranking(call),
    })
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

/// The rows of `input` sorted by `clause`'s partition and then its order, rows equal in both kept in their order, each followed by each call's result, or the error the first of its calls that fails for it raised, so a row limit that stops before that row never raises it, as PostgreSQL's `WindowAgg` computes one row at a time. When `clause` is not `lazy`, the step's first error is raised before any row is read. When `clause` is `lazy`, a partition with such a row whose calls read rows by their place among peers (`order_free`) is refused from its first row when its order has ties, since PostgreSQL's sort may put another peer first and reach other rows.
pub(crate) fn window_rows(
    input: Vec<Vec<Value>>,
    clause: &WindowClause,
    offsets: Option<&Offsets>,
    (over, session): (&Evaluator<'_>, &Session),
) -> Result<Vec<Result<Vec<Value>, EngineError>>, EngineError> {
    let partition: Vec<Comparison> = clause
        .partition
        .iter()
        .map(|key| key.comparison.clone())
        .collect();
    let mut keys: Vec<SortKey> = clause.partition.clone();
    keys.extend(clause.order.iter().cloned());
    let rows: Vec<Vec<Value>> = sorted(input, &keys, session)?;
    let mut answered: Vec<Result<Vec<Value>, EngineError>> = Vec::with_capacity(rows.len());
    let order_free: bool = order_free(clause);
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
        let mut results: Vec<Vec<RowResult>> = Vec::with_capacity(clause.calls.len());
        for call in &clause.calls {
            let part: Partition = Partition {
                rows: partition,
                peers: &peers,
                frames: found.as_deref().unwrap_or_default(),
                exclusion: clause.frame.exclusion,
            };
            results.push(call_results(call, &part, over, session));
        }
        if !clause.lazy {
            first_error(&results)?;
        }
        let tied: bool = peers.starts.len() <= partition.len();
        let refused: bool =
            clause.lazy && !order_free && tied && results.iter().flatten().any(Result::is_err);
        for (index, row) in partition.iter().enumerate() {
            answered.push(match refused {
                true => Err(EngineError::new(
                    FEATURE_NOT_SUPPORTED,
                    UNANSWERED_STATEMENT,
                )),
                false => answered_row(row, &results, index),
            });
        }
        start = end;
    }
    Ok(answered)
}

/// The first error among `results`, call by call, raised before any row of the step is read: a reader that stops early without a row limit, such as `EXISTS`, `IN`, a cursor's `FETCH` or a protocol row limit, cannot tell which tied peer PostgreSQL's sort puts first, so it raises as a full read does.
fn first_error(results: &[Vec<RowResult>]) -> Result<(), EngineError> {
    for result in results.iter().flatten() {
        if let Err(error) = result {
            return Err(error.clone());
        }
    }
    Ok(())
}

/// `row` followed by each call's result in `results` for the row at `index`, or the first error among them.
fn answered_row(
    row: &[Value],
    results: &[Vec<RowResult>],
    index: usize,
) -> Result<Vec<Value>, EngineError> {
    let mut answered: Vec<Value> = row.to_vec();
    for each in results {
        answered.push(each[index].clone()?);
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

/// `call`'s result for each row of `partition`, or the error computing it raised: `ntile`'s count error for every row, since it reads the count on the partition's first row.
fn call_results(
    call: &WindowCall,
    partition: &Partition<'_>,
    over: &Evaluator<'_>,
    session: &Session,
) -> Vec<RowResult> {
    let rows: &[Vec<Value>] = partition.rows;
    let count: usize = rows.len();
    let peers: &Peers = partition.peers;
    let rank = |index: usize| peers.starts[peers.group[index]] as i64 + 1;
    let peer_end = |index: usize| peers.starts[peers.group[index] + 1];
    let to_int = |value: usize| i64::try_from(value).unwrap_or(i64::MAX);
    let values: Vec<Value> = match &call.function {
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
        WindowFunction::Ntile => match ntile(&call.args[0], rows, over) {
            Ok(values) => values,
            Err(error) => return vec![Err(error); count],
        },
        WindowFunction::Lag | WindowFunction::Lead => {
            return rows
                .iter()
                .enumerate()
                .map(|(index, row)| shifted(call, rows, (index, row), over))
                .collect();
        }
        WindowFunction::FirstValue | WindowFunction::LastValue | WindowFunction::NthValue => {
            return (0..count)
                .map(|index| framed_value(call, partition, index, over))
                .collect();
        }
        WindowFunction::Aggregate(aggregate) => {
            return frame_aggregates(aggregate, partition, over, session);
        }
    };
    values.into_iter().map(Ok).collect()
}

/// `first_value`'s, `last_value`'s or `nth_value`'s result for the row at `index` of `partition`: its value argument over the row of its frame the call picks, NULL when the frame has no such row; an `nth_value` position below one refused with 22016.
fn framed_value(
    call: &WindowCall,
    partition: &Partition<'_>,
    index: usize,
    over: &Evaluator<'_>,
) -> RowResult {
    let rows: &[Vec<Value>] = partition.rows;
    let frame: Vec<usize> = partition.frame(index);
    let position: Option<usize> = match call.function {
        WindowFunction::FirstValue => Some(0),
        WindowFunction::LastValue => frame.len().checked_sub(1),
        _ => match over(&call.args[1], &rows[index])? {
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
    match position.and_then(|at| frame.get(at)) {
        Some(at) => over(&call.args[0], &rows[*at]),
        None => Ok(Value::Null),
    }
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

/// `aggregate`'s result over each row's frame of `partition`, its rows read in order: one state carried on while the frame's head stays and its tail grows without exclusions, as PostgreSQL's window aggregation carries it, else a fresh state, as PostgreSQL restarts an aggregate it cannot shrink, both giving the same result. The first row whose frame fails to aggregate gets that error, and so does every row after it, which are never read past it.
fn frame_aggregates(
    aggregate: &Aggregate,
    partition: &Partition<'_>,
    over: &Evaluator<'_>,
    session: &Session,
) -> Vec<RowResult> {
    let count: usize = partition.rows.len();
    let mut values: Vec<RowResult> = Vec::with_capacity(count);
    let mut carried: Option<(State, usize, usize)> = None;
    for current in 0..count {
        match frame_aggregate(
            aggregate,
            partition,
            current,
            (carried.take(), over, session),
        ) {
            Ok((value, kept)) => {
                values.push(Ok(value));
                carried = Some(kept);
            }
            Err(error) => {
                values.resize(count, Err(error));
                break;
            }
        }
    }
    values
}

/// `aggregate`'s result over the frame of the row at `current` of `partition`, carrying on the state `carried` holds from the row before when it may, with the state to carry to the next row and the frame it covers.
fn frame_aggregate(
    aggregate: &Aggregate,
    partition: &Partition<'_>,
    current: usize,
    (carried, over, session): (Option<(State, usize, usize)>, &Evaluator<'_>, &Session),
) -> Result<(Value, (State, usize, usize)), EngineError> {
    let (head, tail): (usize, usize) = partition.frames[current];
    let tail: usize = tail.max(head);
    let (mut state, from): (State, usize) = match carried {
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
    let value: Value = finished(aggregate, state.clone(), session)?;
    Ok((value, (state, head, tail)))
}
