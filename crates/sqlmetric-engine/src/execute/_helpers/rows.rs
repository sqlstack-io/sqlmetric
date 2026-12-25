//! The rows of a bound plan, step by step, as PostgreSQL's executor computes them.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::bind::main::presorted_keys::presorted_keys;
use crate::bind::models::{
    Bound, Comparison, Expr, JoinSide, MetricScan, Plan, SetOperation, Sublink,
};
use crate::constants::{INVALID_LIMIT, INVALID_OFFSET, MAX_SERIES_VALUES, PROGRAM_LIMIT_EXCEEDED};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::main::series_values::series_values;
use crate::eval::models::Inputs;
use crate::eval::types::Sublinks;
use crate::execute::_helpers::aggregates::{
    Evaluator, Group, finished_group, grouped_rows, presorted,
};
use crate::execute::_helpers::ordering::{grouping_keys, same, sorted};
use crate::execute::_helpers::windows::{clause_offsets, window_rows};
use crate::values::models::{Session, Value};

/// Rows pulled one at a time; the first error ends them.
type Rows<'a> = Box<dyn Iterator<Item = Result<Vec<Value>, EngineError>> + 'a>;

/// The rows of a statement's subqueries in expressions, with the statement's parameters in its session: one reading no column of the query around it computed once, when first asked for, as PostgreSQL computes an initplan or a hashed subplan once per execution, and kept in `kept`, which the subqueries inside a correlated one share; a correlated one computed each time with `outer` holding the values it reads.
#[derive(Debug)]
pub(crate) struct SublinkRows<'a> {
    pub(crate) parameters: &'a [Value],
    pub(crate) session: &'a Session,
    pub(crate) kept: &'a RefCell<HashMap<usize, Rc<Vec<Vec<Value>>>>>,
    pub(crate) outer: Vec<Value>,
}

impl Sublinks for SublinkRows<'_> {
    fn rows(
        &self,
        sublink: &Sublink,
        outer: &[Value],
        limit: usize,
    ) -> Result<Rc<Vec<Vec<Value>>>, EngineError> {
        if !sublink.args.is_empty() {
            let correlated: SublinkRows = SublinkRows {
                outer: outer.to_vec(),
                ..*self
            };
            let rows: Vec<Vec<Value>> = plan_rows(
                &sublink.query.plan,
                self.parameters,
                self.session,
                &correlated,
            )
            .take(limit)
            .collect::<Result<_, _>>()?;
            return Ok(Rc::new(rows));
        }
        if let Some(rows) = self.kept.borrow().get(&sublink.slot) {
            return Ok(Rc::clone(rows));
        }
        let rows: Vec<Vec<Value>> =
            plan_rows(&sublink.query.plan, self.parameters, self.session, self)
                .take(limit)
                .collect::<Result<_, _>>()?;
        let rows: Rc<Vec<Vec<Value>>> = Rc::new(rows);
        self.kept
            .borrow_mut()
            .insert(sublink.slot, Rc::clone(&rows));
        Ok(rows)
    }

    fn scan(
        &self,
        sublink: &Sublink,
        outer: &[Value],
        each: &mut dyn FnMut(&[Value]) -> Result<bool, EngineError>,
    ) -> Result<(), EngineError> {
        let correlated: SublinkRows = SublinkRows {
            outer: outer.to_vec(),
            ..*self
        };
        for row in plan_rows(
            &sublink.query.plan,
            self.parameters,
            self.session,
            &correlated,
        ) {
            if each(&row?)? {
                break;
            }
        }
        Ok(())
    }

    fn outer(&self) -> &[Value] {
        &self.outer
    }
}

/// The rows `plan` answers with the statement's `parameters` in `session`, pulled one at a time as PostgreSQL's executor pulls them: each step computes a row only when the step above asks for it, so a `LIMIT` that has its rows, or a `LIMIT 0`, leaves later rows uncomputed and their errors unraised, and one row passes every filter and projection before the next is read; a sort and the set operations other than `UNION ALL` read every row of their inputs on their first pull, as PostgreSQL's do.
pub(crate) fn plan_rows<'a>(
    plan: &'a Plan,
    parameters: &'a [Value],
    session: &'a Session,
    sublinks: &'a dyn Sublinks,
) -> Rows<'a> {
    let over = move |bound: &Bound, row: &[Value]| -> Result<Value, EngineError> {
        let inputs: Inputs = Inputs {
            parameters,
            row,
            sublinks: Some(sublinks),
        };
        evaluate(bound, &inputs, session)
    };
    let rows = move |plan: &'a Plan| plan_rows(plan, parameters, session, sublinks);
    match plan {
        Plan::OneRow => Box::new(std::iter::once(Ok(Vec::new()))),
        Plan::Table(table) => Box::new(table.rows.iter().cloned().map(Ok)),
        Plan::Product(left, right) => nested_loop(rows(left), rows(right)),
        Plan::Subquery(query, _) => rows(&query.plan),
        Plan::MetricScan(scan) => deferred(move || {
            let fetched: Vec<Vec<Value>> = scan.view.source.rows(&scan.request)?;
            Ok(Box::new(
                fetched
                    .into_iter()
                    .map(move |values| Ok(view_row(scan, values))),
            ))
        }),
        Plan::SetExpand(expansion) => {
            Box::new(rows(&expansion.input).flat_map(move |row| -> Rows<'a> {
                let expanded = match row {
                    Ok(row) => expanded_rows(&expansion.calls, row, (&over, session)),
                    Err(error) => Err(error),
                };
                match expanded {
                    Ok(rows) => Box::new(rows.map(Ok)),
                    Err(error) => Box::new(std::iter::once(Err(error))),
                }
            }))
        }
        Plan::FunctionScan(scan) => deferred(move || {
            let values: Vec<Value> = call_values(&scan.call, &[], (&over, session))?;
            let ordinality: bool = scan.ordinality;
            Ok(Box::new(values.into_iter().zip(1_i64..).map(
                move |(value, position)| {
                    Ok(match ordinality {
                        true => vec![value, Value::Int8(position)],
                        false => vec![value],
                    })
                },
            )))
        }),
        Plan::OuterJoin(side, left, right, on) => {
            let widths: [usize; 2] = [left.width(), right.width()];
            let holds_on = move |row: &[Value]| holds(on, row, &over);
            outer_join(*side, [rows(left), rows(right)], widths, holds_on)
        }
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
        Plan::Aggregate(input, groups, comparisons, aggregates) => deferred(move || {
            let step = (
                groups.as_slice(),
                comparisons.as_slice(),
                aggregates.as_slice(),
            );
            let keys = presorted_keys(aggregates);
            let found: Vec<Group> = match keys.is_empty() {
                true => grouped_rows(rows(input), step, &over, session)?,
                false => {
                    let input = presorted(rows(input), &keys, &over, session)?;
                    grouped_rows(input.into_iter().map(Ok), step, &over, session)?
                }
            };
            Ok(Box::new(found.into_iter().map(move |group| {
                finished_group(group, aggregates, session)
            })))
        }),
        Plan::Window(input, clause) => deferred(move || {
            let offsets = clause_offsets(clause, &over)?;
            let input: Vec<Vec<Value>> = rows(input).collect::<Result<_, _>>()?;
            let answered = window_rows(input, clause, offsets.as_ref(), (&over, session))?;
            Ok(Box::new(answered.into_iter().map(Ok)))
        }),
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

/// An outer join of the `sides`' rows, of `widths` columns each: each row of the outer side, the right for a right join and else the left, joined with every row of the inner side `holds_on` holds for, over the left's columns then the right's, or, matching none, with NULLs for the inner's columns; for a full join, then each inner row no outer row matched, with NULLs for the outer's. The inner side is read whole on the first pull.
fn outer_join<'a>(
    side: JoinSide,
    [left, right]: [Rows<'a>; 2],
    widths: [usize; 2],
    holds_on: impl Fn(&[Value]) -> Result<bool, EngineError> + 'a,
) -> Rows<'a> {
    let swapped: bool = side == JoinSide::Right;
    let full: bool = side == JoinSide::Full;
    let (mut outer, inner): (Rows<'a>, Rows<'a>) = match swapped {
        true => (right, left),
        false => (left, right),
    };
    let (outer_width, inner_width) = match swapped {
        true => (widths[1], widths[0]),
        false => (widths[0], widths[1]),
    };
    let pair = move |outer_row: &[Value], inner_row: &[Value]| -> Vec<Value> {
        match swapped {
            true => inner_row.iter().chain(outer_row).cloned().collect(),
            false => outer_row.iter().chain(inner_row).cloned().collect(),
        }
    };
    let mut inner: Option<Rows<'a>> = Some(inner);
    let mut kept: Vec<Vec<Value>> = Vec::new();
    let mut matched: Vec<bool> = Vec::new();
    let mut current: Option<(Vec<Value>, usize, bool)> = None;
    let mut unmatched: usize = 0;
    let mut outer_done: bool = false;
    Box::new(std::iter::from_fn(move || {
        loop {
            if let Some(rows) = inner.take() {
                match rows.collect::<Result<Vec<_>, _>>() {
                    Ok(rows) => {
                        matched = vec![false; rows.len()];
                        kept = rows;
                    }
                    Err(error) => return Some(Err(error)),
                }
            }
            if outer_done {
                while unmatched < kept.len() {
                    unmatched += 1;
                    if full && !matched[unmatched - 1] {
                        let nulls: Vec<Value> = vec![Value::Null; outer_width];
                        return Some(Ok(pair(&nulls, &kept[unmatched - 1])));
                    }
                }
                return None;
            }
            let Some((row, position, found)) = &mut current else {
                match outer.next() {
                    Some(Ok(row)) => current = Some((row, 0, false)),
                    Some(Err(error)) => return Some(Err(error)),
                    None => outer_done = true,
                }
                continue;
            };
            while *position < kept.len() {
                *position += 1;
                let joined: Vec<Value> = pair(row, &kept[*position - 1]);
                match holds_on(&joined) {
                    Ok(true) => {
                        *found = true;
                        matched[*position - 1] = true;
                        return Some(Ok(joined));
                    }
                    Ok(false) => {}
                    Err(error) => return Some(Err(error)),
                }
            }
            let missed: bool = !*found;
            let row: Vec<Value> = std::mem::take(row);
            current = None;
            if missed {
                let nulls: Vec<Value> = vec![Value::Null; inner_width];
                return Some(Ok(pair(&row, &nulls)));
            }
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

/// The values `call`, a set-returning function call, answers over `row`: its arguments computed by `over`, an `unnest` its array's elements and a `generate_subscripts` its subscripts, none for NULL, a `generate_series` its series in `session`; more than `MAX_SERIES_VALUES` values stop the statement with 54000, since the engine holds them in memory.
fn call_values(
    call: &Bound,
    row: &[Value],
    (over, session): (&Evaluator<'_>, &Session),
) -> Result<Vec<Value>, EngineError> {
    let args: Vec<Value> = call
        .children()
        .into_iter()
        .map(|arg| over(arg, row))
        .collect::<Result<_, _>>()?;
    if let Expr::Call(op, _) = &call.expr
        && let Some(values) = op.array_values(&args)
    {
        return Ok(values);
    }
    series_values(&args, call.sql_type.pg_type, session, MAX_SERIES_VALUES)?.ok_or_else(|| {
        EngineError::new(
            PROGRAM_LIMIT_EXCEEDED,
            format!(
                "sqlmetric dev answers a generate_series of at most {MAX_SERIES_VALUES} values; this one has more"
            ),
        )
    })
}

/// The rows one input row expands to under a `SELECT`'s set-returning function calls, made one at a time: the row followed by each call's value at the next position, NULL past a call's last.
struct ExpandedRows {
    row: Vec<Value>,
    series: Vec<Vec<Value>>,
    position: usize,
    count: usize,
}

impl Iterator for ExpandedRows {
    type Item = Vec<Value>;

    fn next(&mut self) -> Option<Vec<Value>> {
        if self.position == self.count {
            return None;
        }
        let mut expanded: Vec<Value> = Vec::with_capacity(self.row.len() + self.series.len());
        expanded.extend(self.row.iter().cloned());
        for values in &self.series {
            expanded.push(values.get(self.position).cloned().unwrap_or(Value::Null));
        }
        self.position += 1;
        Some(expanded)
    }
}

/// The rows `row` expands to under `calls`, as PostgreSQL's `ProjectSet` expands it: each call's values over it in lockstep, the shorter padded with NULL, each value row `row` followed by one value of each call; none when every call answers none.
fn expanded_rows(
    calls: &[Bound],
    row: Vec<Value>,
    (over, session): (&Evaluator<'_>, &Session),
) -> Result<ExpandedRows, EngineError> {
    let mut series: Vec<Vec<Value>> = Vec::with_capacity(calls.len());
    for call in calls {
        series.push(call_values(call, &row, (over, session))?);
    }
    let count: usize = series.iter().map(Vec::len).max().unwrap_or(0);
    Ok(ExpandedRows {
        row,
        series,
        position: 0,
        count,
    })
}

/// `values`, one row of `scan`'s metric query, its grouped dimensions' values then its metrics', placed in the view's columns, NULL in the rest.
fn view_row(scan: &MetricScan, values: Vec<Value>) -> Vec<Value> {
    let mut row: Vec<Value> = vec![Value::Null; scan.view.columns.len()];
    let names = scan.request.group_by.iter().chain(&scan.request.metrics);
    for (name, value) in names.zip(values) {
        if let Some(position) = scan
            .view
            .columns
            .iter()
            .position(|(column, _)| column == name)
        {
            row[position] = value;
        }
    }
    row
}
