//! The rows of a bound plan, step by step, as PostgreSQL's executor computes them.

use crate::bind::models::{Bound, Comparison, Plan, SetOperation};
use crate::constants::{INVALID_LIMIT, INVALID_OFFSET};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::execute::_helpers::ordering::{grouping_keys, same, sorted};
use crate::values::models::{Session, Value};

/// The rows `plan` answers with the statement's `parameters` in `session`; when the step above wants only the first `wanted`, as a `LIMIT` does, a filter, projection, `DISTINCT` or `UNION ALL` stops once it has them, as PostgreSQL's executor pulls no more rows, so a later row's error is not raised; a sort and the other set operations read every row first, as PostgreSQL's do.
pub(crate) fn plan_rows(
    plan: &Plan,
    parameters: &[Value],
    session: &Session,
    wanted: Option<usize>,
) -> Result<Vec<Vec<Value>>, EngineError> {
    let over = |bound: &Bound, row: &[Value]| -> Result<Value, EngineError> {
        evaluate(bound, &Inputs { parameters, row }, session)
    };
    let enough = |rows: &[Vec<Value>]| wanted.is_some_and(|wanted| rows.len() >= wanted);
    match plan {
        Plan::OneRow => Ok(vec![Vec::new()]),
        Plan::Table(table) => Ok(table
            .rows
            .iter()
            .take(wanted.unwrap_or(usize::MAX))
            .cloned()
            .collect()),
        Plan::Product(left, right) => {
            let inner: Vec<Vec<Value>> = plan_rows(right, parameters, session, None)?;
            let mut joined: Vec<Vec<Value>> = Vec::new();
            for outer in plan_rows(left, parameters, session, None)? {
                for row in &inner {
                    if enough(&joined) {
                        return Ok(joined);
                    }
                    joined.push(outer.iter().chain(row).cloned().collect());
                }
            }
            Ok(joined)
        }
        Plan::Values(rows) => {
            let mut computed: Vec<Vec<Value>> = Vec::with_capacity(rows.len());
            for row in rows {
                let mut values: Vec<Value> = Vec::with_capacity(row.len());
                for cell in row {
                    values.push(over(cell, &[])?);
                }
                computed.push(values);
            }
            Ok(computed)
        }
        Plan::Filter(input, condition) => {
            let mut kept: Vec<Vec<Value>> = Vec::new();
            for row in plan_rows(input, parameters, session, None)? {
                if enough(&kept) {
                    break;
                }
                if over(condition, &row)? == Value::Bool(true) {
                    kept.push(row);
                }
            }
            Ok(kept)
        }
        Plan::Project(input, targets) => {
            let mut projected: Vec<Vec<Value>> = Vec::new();
            for row in plan_rows(input, parameters, session, wanted)? {
                if enough(&projected) {
                    break;
                }
                projected.push(
                    targets
                        .iter()
                        .map(|target| over(target, &row))
                        .collect::<Result<_, _>>()?,
                );
            }
            Ok(projected)
        }
        Plan::Sort(input, keys) => {
            sorted(plan_rows(input, parameters, session, None)?, keys, session)
        }
        Plan::Limit(input, offset, count) => {
            let skipped: usize =
                row_count(offset.as_ref(), &over, INVALID_OFFSET, "OFFSET")?.unwrap_or(0);
            let count: Option<usize> = row_count(count.as_ref(), &over, INVALID_LIMIT, "LIMIT")?;
            let count: Option<usize> = match (count, wanted) {
                (Some(count), Some(wanted)) => Some(count.min(wanted)),
                (count, wanted) => count.or(wanted),
            };
            let pulled: Option<usize> = count.map(|count| count.saturating_add(skipped));
            let rows = plan_rows(input, parameters, session, pulled)?
                .into_iter()
                .skip(skipped);
            Ok(match count {
                Some(count) => rows.take(count).collect(),
                None => rows.collect(),
            })
        }
        Plan::Unique(input, comparisons) => unique(
            plan_rows(input, parameters, session, None)?,
            comparisons,
            wanted,
            session,
        ),
        Plan::SetOperation(SetOperation::Union { all: true }, left, right, _) => {
            let mut rows: Vec<Vec<Value>> = plan_rows(left, parameters, session, wanted)?;
            if !enough(&rows) {
                let rest: Option<usize> = wanted.map(|wanted| wanted - rows.len());
                rows.extend(plan_rows(right, parameters, session, rest)?);
            }
            Ok(rows)
        }
        Plan::SetOperation(operation, left, right, comparisons) => set_operation(
            *operation,
            [
                plan_rows(left, parameters, session, None)?,
                plan_rows(right, parameters, session, None)?,
            ],
            comparisons,
            session,
        ),
    }
}

/// The rows a `LIMIT` or `OFFSET` of `bound` counts: none for no clause or NULL, which PostgreSQL reads as no limit; refused with `code` when negative, as PostgreSQL refuses it.
fn row_count(
    bound: Option<&Bound>,
    over: &dyn Fn(&Bound, &[Value]) -> Result<Value, EngineError>,
    code: &'static str,
    clause: &str,
) -> Result<Option<usize>, EngineError> {
    let Some(bound) = bound else {
        return Ok(None);
    };
    match over(bound, &[])? {
        Value::Int8(count) if count < 0 => Err(EngineError::new(
            code,
            format!("{clause} must not be negative"),
        )),
        Value::Int8(count) => Ok(Some(usize::try_from(count).unwrap_or(usize::MAX))),
        _ => Ok(None),
    }
}

/// The first row of each run of rows equal by `comparisons`, stopping at `wanted` rows.
fn unique(
    rows: Vec<Vec<Value>>,
    comparisons: &[Comparison],
    wanted: Option<usize>,
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
    let mut kept: Vec<Vec<Value>> = Vec::new();
    for row in rows {
        if wanted.is_some_and(|wanted| kept.len() >= wanted) {
            break;
        }
        let repeated: bool = match kept.last() {
            Some(last) => same(comparisons, last, &row, session)?,
            None => false,
        };
        if !repeated {
            kept.push(row);
        }
    }
    Ok(kept)
}

/// `operation` over `left` and `right`, rows matched in every column of `comparisons`: `UNION ALL` appends them; the others bring equal rows together and keep, of each group, the first left row as many times as PostgreSQL's set operation counts it: once for `UNION`, `INTERSECT` and `EXCEPT` when it keeps the group, the smaller of the two sides' counts for `INTERSECT ALL`, and the left's count less the right's for `EXCEPT ALL`.
fn set_operation(
    operation: SetOperation,
    [left, right]: [Vec<Vec<Value>>; 2],
    comparisons: &[Comparison],
    session: &Session,
) -> Result<Vec<Vec<Value>>, EngineError> {
    if operation == (SetOperation::Union { all: true }) {
        return Ok(left.into_iter().chain(right).collect());
    }
    let width: usize = comparisons.len();
    let tagged: Vec<Vec<Value>> = left
        .into_iter()
        .map(|row| (row, true))
        .chain(right.into_iter().map(|row| (row, false)))
        .map(|(mut row, from_left)| {
            row.push(Value::Bool(from_left));
            row
        })
        .collect();
    let rows: Vec<Vec<Value>> = sorted(tagged, &grouping_keys(comparisons), session)?;
    let mut answered: Vec<Vec<Value>> = Vec::new();
    let mut start: usize = 0;
    while start < rows.len() {
        let mut end: usize = start + 1;
        while end < rows.len() && same(comparisons, &rows[start], &rows[end], session)? {
            end += 1;
        }
        let group: &[Vec<Value>] = &rows[start..end];
        let from_left = |row: &&Vec<Value>| row[width] == Value::Bool(true);
        let lefts: usize = group.iter().filter(from_left).count();
        let rights: usize = group.len() - lefts;
        let kept: usize = match operation {
            SetOperation::Union { .. } => 1,
            SetOperation::Intersect { all: false } => usize::from(lefts > 0 && rights > 0),
            SetOperation::Intersect { all: true } => lefts.min(rights),
            SetOperation::Except { all: false } => usize::from(lefts > 0 && rights == 0),
            SetOperation::Except { all: true } => lefts.saturating_sub(rights),
        };
        let first: &Vec<Value> = group.iter().find(from_left).unwrap_or(&group[0]);
        answered.extend(std::iter::repeat_n(first[..width].to_vec(), kept));
        start = end;
    }
    Ok(answered)
}
