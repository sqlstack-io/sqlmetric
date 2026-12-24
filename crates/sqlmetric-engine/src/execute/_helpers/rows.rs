//! The rows of a bound plan, step by step, as PostgreSQL's executor computes them.

use crate::bind::models::{Bound, Comparison, Plan, SetOperation};
use crate::constants::{INVALID_LIMIT, INVALID_OFFSET};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::execute::_helpers::ordering::{grouping_keys, same, sorted};
use crate::values::models::{Session, Value};

/// What computes an expression over a row.
type Evaluator<'a> = dyn Fn(&Bound, &[Value]) -> Result<Value, EngineError> + 'a;

/// Rows pulled one at a time; the first error ends them.
type Rows<'a> = Box<dyn Iterator<Item = Result<Vec<Value>, EngineError>> + 'a>;

/// The rows `plan` answers with the statement's `parameters` in `session`, pulled one at a time as PostgreSQL's executor pulls them: each step computes a row only when the step above asks for it, so a `LIMIT` that has its rows, or a `LIMIT 0`, leaves later rows uncomputed and their errors unraised, and one row passes every filter and projection before the next is read; a sort and the set operations other than `UNION ALL` read every row of their inputs on their first pull, as PostgreSQL's do.
pub(crate) fn plan_rows<'a>(
    plan: &'a Plan,
    parameters: &'a [Value],
    session: &'a Session,
) -> Rows<'a> {
    let over = move |bound: &Bound, row: &[Value]| -> Result<Value, EngineError> {
        evaluate(bound, &Inputs { parameters, row }, session)
    };
    let rows = move |plan: &'a Plan| plan_rows(plan, parameters, session);
    match plan {
        Plan::OneRow => Box::new(std::iter::once(Ok(Vec::new()))),
        Plan::Table(table) => Box::new(table.rows.iter().cloned().map(Ok)),
        Plan::Product(left, right) => nested_loop(rows(left), rows(right)),
        Plan::Subquery(query, _) => rows(&query.plan),
        Plan::Values(values) => Box::new(values.iter().map(move |row| computed(row, &[], &over))),
        Plan::Filter(input, quals) => Box::new(rows(input).filter_map(move |row| match row {
            Ok(row) => match holds(quals, &row, &over) {
                Ok(true) => Some(Ok(row)),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            },
            Err(error) => Some(Err(error)),
        })),
        Plan::Gate(input, quals) => deferred(move || {
            Ok(match holds(quals, &[], &over)? {
                true => rows(input),
                false => Box::new(std::iter::empty()),
            })
        }),
        Plan::Project(input, targets) => {
            Box::new(rows(input).map(move |row| computed(targets, &row?, &over)))
        }
        Plan::Sort(input, keys) => deferred(move || {
            let read: Vec<Vec<Value>> = rows(input).collect::<Result<_, _>>()?;
            Ok(Box::new(sorted(read, keys, session)?.into_iter().map(Ok)))
        }),
        Plan::Limit(input, offset, count) => deferred(move || {
            let mut skipped: usize =
                row_count(offset.as_ref(), &over, INVALID_OFFSET, "OFFSET")?.unwrap_or(0);
            let count: Option<usize> = row_count(count.as_ref(), &over, INVALID_LIMIT, "LIMIT")?;
            if count == Some(0) {
                return Ok(Box::new(std::iter::empty()));
            }
            let past_offset = rows(input).filter(move |row| match (row, skipped) {
                (Ok(_), 1..) => {
                    skipped -= 1;
                    false
                }
                _ => true,
            });
            Ok(Box::new(past_offset.take(count.unwrap_or(usize::MAX))))
        }),
        Plan::Unique(input, comparisons) => {
            let mut last: Option<Vec<Value>> = None;
            Box::new(rows(input).filter_map(move |row| {
                let row: Vec<Value> = match row {
                    Ok(row) => row,
                    Err(error) => return Some(Err(error)),
                };
                let repeated: Result<bool, EngineError> = match &last {
                    Some(last) => same(comparisons, last, &row, session),
                    None => Ok(false),
                };
                match repeated {
                    Ok(true) => None,
                    Ok(false) => {
                        last = Some(row.clone());
                        Some(Ok(row))
                    }
                    Err(error) => Some(Err(error)),
                }
            }))
        }
        Plan::SetOperation(SetOperation::Union { all: true }, left, right, _) => {
            Box::new(rows(left).chain(rows(right)))
        }
        Plan::SetOperation(operation, left, right, comparisons) => deferred(move || {
            let left: Vec<Vec<Value>> = rows(left).collect::<Result<_, _>>()?;
            let right: Vec<Vec<Value>> = rows(right).collect::<Result<_, _>>()?;
            let answered = set_operation(*operation, [left, right], comparisons, session)?;
            Ok(Box::new(answered.into_iter().map(Ok)))
        }),
    }
}

/// The rows `make` returns, made on the first pull, as a PostgreSQL step does its setup work on its first call.
fn deferred<'a>(make: impl FnOnce() -> Result<Rows<'a>, EngineError> + 'a) -> Rows<'a> {
    let mut make = Some(make);
    let mut made: Option<Rows<'a>> = None;
    Box::new(std::iter::from_fn(move || {
        if let Some(make) = make.take() {
            match make() {
                Ok(rows) => made = Some(rows),
                Err(error) => return Some(Err(error)),
            }
        }
        made.as_mut()?.next()
    }))
}

/// Every `outer` row joined with every `inner` row, as PostgreSQL's nested loop over a materialized inner side joins them: the inner side is first read only once there is an outer row, a row at a time as the first outer row's joins are pulled, and kept for the outer rows after it; every outer row is read even when the inner side has none.
fn nested_loop<'a>(mut outer: Rows<'a>, inner: Rows<'a>) -> Rows<'a> {
    let mut inner: Option<Rows<'a>> = Some(inner);
    let mut kept: Vec<Vec<Value>> = Vec::new();
    let mut current: Option<Vec<Value>> = None;
    let mut position: usize = 0;
    Box::new(std::iter::from_fn(move || {
        loop {
            let Some(left) = &current else {
                match outer.next()? {
                    Ok(row) => current = Some(row),
                    Err(error) => return Some(Err(error)),
                }
                position = 0;
                continue;
            };
            if position == kept.len() {
                match inner.as_mut().and_then(Iterator::next) {
                    Some(Ok(row)) => kept.push(row),
                    Some(Err(error)) => return Some(Err(error)),
                    None => {
                        inner = None;
                        current = None;
                        continue;
                    }
                }
            }
            position += 1;
            return Some(Ok(left
                .iter()
                .chain(&kept[position - 1])
                .cloned()
                .collect()));
        }
    }))
}

/// Each of `exprs` computed over `row`, in order.
fn computed(
    exprs: &[Bound],
    row: &[Value],
    over: &Evaluator<'_>,
) -> Result<Vec<Value>, EngineError> {
    let mut values: Vec<Value> = Vec::with_capacity(exprs.len());
    for expr in exprs {
        values.push(over(expr, row)?);
    }
    Ok(values)
}

/// Whether every one of `quals` is true over `row`, tried in order and stopping at the first that is false or NULL, as `ExecQual` does.
fn holds(quals: &[Bound], row: &[Value], over: &Evaluator<'_>) -> Result<bool, EngineError> {
    for qual in quals {
        if over(qual, row)? != Value::Bool(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The rows a `LIMIT` or `OFFSET` of `bound` counts: none for no clause or NULL, which PostgreSQL reads as no limit; refused with `code` when negative, as PostgreSQL refuses it.
fn row_count(
    bound: Option<&Bound>,
    over: &Evaluator<'_>,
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
