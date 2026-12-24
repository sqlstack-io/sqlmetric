//! A window's frames over a partition's rows as PostgreSQL 17's `WindowAgg` node finds them: its offsets read once, its peer groups, and each row's frame head and tail, with `RANGE` offsets tested by the `in_range` functions of the integer, `numeric`, float and date and time types.

use std::cmp::Ordering;

use crate::bind::models::{Exclusion, Frame, FrameBound, FrameKind, SortKey};
use crate::constants::{INVALID_PRECEDING_OR_FOLLOWING_SIZE, NULL_VALUE_NOT_ALLOWED};
use crate::errors::EngineError;
use crate::eval::main::in_range::in_range;
use crate::execute::_helpers::aggregates::Evaluator;
use crate::execute::_helpers::ordering::by_keys;
use crate::values::models::{Session, Value};

/// A frame's start and end offsets, NULL where it has none.
pub(crate) struct Offsets {
    pub(crate) start: Value,
    pub(crate) end: Value,
}

/// A partition's peer groups: each row's group, and where each group starts, then the partition's row count.
pub(crate) struct Peers {
    pub(crate) group: Vec<usize>,
    pub(crate) starts: Vec<usize>,
}

/// `frame`'s offsets, computed once as `ExecWindowAgg` computes them on its first call: a NULL one refused with 22004, a negative `ROWS` or `GROUPS` one with 22013.
pub(crate) fn frame_offsets(frame: &Frame, over: &Evaluator<'_>) -> Result<Offsets, EngineError> {
    let offset = |bound: &FrameBound, side: &str| -> Result<Value, EngineError> {
        let (FrameBound::Preceding(offset) | FrameBound::Following(offset)) = bound else {
            return Ok(Value::Null);
        };
        let value: Value = over(offset, &[])?;
        if value == Value::Null {
            return Err(EngineError::new(
                NULL_VALUE_NOT_ALLOWED,
                format!("frame {side} offset must not be null"),
            ));
        }
        if frame.kind != FrameKind::Range && matches!(value, Value::Int8(count) if count < 0) {
            return Err(EngineError::new(
                INVALID_PRECEDING_OR_FOLLOWING_SIZE,
                format!("frame {side} offset must not be negative"),
            ));
        }
        Ok(value)
    };
    Ok(Offsets {
        start: offset(&frame.start, "starting")?,
        end: offset(&frame.end, "ending")?,
    })
}

/// The peer groups of `rows`, a partition sorted by `order`: rows equal in every key; all one group without `ORDER BY`.
pub(crate) fn peers(
    rows: &[Vec<Value>],
    order: &[SortKey],
    session: &Session,
) -> Result<Peers, EngineError> {
    let mut group: Vec<usize> = Vec::with_capacity(rows.len());
    let mut starts: Vec<usize> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let new_group: bool = match index {
            0 => true,
            _ => by_keys(order, &rows[index - 1], row, session)? != Ordering::Equal,
        };
        if new_group {
            starts.push(index);
        }
        group.push(starts.len() - 1);
    }
    starts.push(rows.len());
    Ok(Peers { group, starts })
}

/// Each row's frame over `rows`, a partition sorted by `order` with `peers`: the index of its first row and one past its last, found as `update_frameheadpos` and `update_frametailpos` find them, a `RANGE` offset's head and tail each moving only forward through the partition.
pub(crate) fn frames(
    rows: &[Vec<Value>],
    (peers, order, session): (&Peers, &[SortKey], &Session),
    frame: &Frame,
    offsets: &Offsets,
) -> Result<Vec<(usize, usize)>, EngineError> {
    let count: usize = rows.len();
    let mut found: Vec<(usize, usize)> = Vec::with_capacity(count);
    let (mut range_head, mut range_tail): (usize, usize) = (0, 0);
    for current in 0..count {
        let group: usize = peers.group[current];
        let groups: usize = peers.starts.len() - 1;
        let head: usize = match &frame.start {
            FrameBound::UnboundedPreceding => 0,
            FrameBound::CurrentRow => match frame.kind {
                FrameKind::Rows => current,
                FrameKind::Range | FrameKind::Groups => peers.starts[group],
            },
            bound => {
                let preceding: bool = matches!(bound, FrameBound::Preceding(_));
                match frame.kind {
                    FrameKind::Rows => moved(current, &offsets.start, preceding, count),
                    FrameKind::Groups => {
                        let at: usize = moved(group, &offsets.start, preceding, groups);
                        peers.starts[at]
                    }
                    FrameKind::Range => {
                        range_head = range_bound(
                            (rows, order, session),
                            current,
                            range_head,
                            (&offsets.start, preceding, true),
                        )?;
                        range_head
                    }
                }
            }
        };
        let tail: usize = match &frame.end {
            FrameBound::UnboundedFollowing => count,
            FrameBound::CurrentRow => match frame.kind {
                FrameKind::Rows => current + 1,
                FrameKind::Range | FrameKind::Groups => peers.starts[group + 1],
            },
            bound => {
                let preceding: bool = matches!(bound, FrameBound::Preceding(_));
                match frame.kind {
                    FrameKind::Rows => moved(current + 1, &offsets.end, preceding, count),
                    FrameKind::Groups => {
                        let after: usize = moved(group + 1, &offsets.end, preceding, groups);
                        peers.starts[after]
                    }
                    FrameKind::Range => {
                        range_tail = range_bound(
                            (rows, order, session),
                            current,
                            range_tail,
                            (&offsets.end, preceding, false),
                        )?;
                        range_tail
                    }
                }
            }
        };
        found.push((head, tail));
    }
    Ok(found)
}

/// `position` moved back by `offset`, a `bigint`, when `preceding`, else forward, kept within 0 and `limit`.
fn moved(position: usize, offset: &Value, preceding: bool, limit: usize) -> usize {
    let Value::Int8(offset) = offset else {
        return position;
    };
    let offset: usize = usize::try_from(*offset).unwrap_or(usize::MAX);
    match preceding {
        true => position.saturating_sub(offset),
        false => position.saturating_add(offset).min(limit),
    }
}

/// A `RANGE` offset frame's head, when `head`, else its tail, for the row at `current`, searched forward from `from`: the head is the first row in range of the current row's value, the tail the first row past it, NULLs placed by the order's `NULLS FIRST` as PostgreSQL places them.
fn range_bound(
    (rows, order, session): (&[Vec<Value>], &[SortKey], &Session),
    current: usize,
    from: usize,
    (offset, preceding, head): (&Value, bool, bool),
) -> Result<usize, EngineError> {
    let key: &SortKey = &order[0];
    let column: usize = key.comparison.column;
    let (mut sub, mut less): (bool, bool) = (preceding, !head);
    if key.descending {
        sub = !sub;
        less = !less;
    }
    let current_value: &Value = &rows[current][column];
    let mut position: usize = from;
    while position < rows.len() {
        let value: &Value = &rows[position][column];
        let (null, current_null): (bool, bool) =
            (*value == Value::Null, *current_value == Value::Null);
        let stop: bool = match (null || current_null, head, key.nulls_first) {
            (true, true, true) => !null || current_null,
            (true, true, false) => null || !current_null,
            (true, false, true) => !null,
            (true, false, false) => !current_null,
            (false, true, _) => in_range((value, current_value), offset, (sub, less), session)?,
            (false, false, _) => !in_range((value, current_value), offset, (sub, less), session)?,
        };
        if stop {
            break;
        }
        position += 1;
    }
    Ok(position)
}

/// Whether `row`, in the frame of the row at `current`, is left out by `exclusion`.
pub(crate) fn excluded(exclusion: Exclusion, peers: &Peers, row: usize, current: usize) -> bool {
    let peer: bool = peers.group[row] == peers.group[current];
    match exclusion {
        Exclusion::NoOthers => false,
        Exclusion::CurrentRow => row == current,
        Exclusion::Group => peer,
        Exclusion::Ties => peer && row != current,
    }
}
