//! The rows of a bound plan, step by step, as PostgreSQL's executor computes them.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::bind::main::presorted_keys::presorted_keys;
use crate::bind::models::{
    Bound, Comparison, Expr, HashClass, JoinSide, MetricScan, Plan, RecursiveUnion, SetOperation,
    Sublink,
};
use crate::constants::{
    FEATURE_NOT_SUPPORTED, INVALID_LIMIT, INVALID_OFFSET, MAX_JOINED_PAIRS, MAX_PRODUCT_ROWS,
    MAX_RECURSIVE_ROWS, MAX_SERIES_VALUES, PROGRAM_LIMIT_EXCEEDED, QUERY_CANCELED,
    TOO_MANY_JOINED_PAIRS, TOO_MANY_JOINED_ROWS, TOO_MANY_RECURSIVE_ROWS, UNANSWERED_STATEMENT,
};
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
use crate::execute::models::{HashKey, Table};
use crate::values::models::{Session, Value};

/// Rows pulled one at a time; the first error ends them.
type Rows<'a> = Box<dyn Iterator<Item = Result<Vec<Value>, EngineError>> + 'a>;

/// The inner rows by the keys they compute, each key's rows in their order.
type KeyedRows = HashMap<Vec<HashKey>, Vec<usize>>;

/// The keys of one row: the `HashKey` of each value its key expressions compute; `Null` when one is NULL, which no equality holds for; `Unkeyed` when one is a value no `HashKey` holds.
enum RowKey {
    Found(Vec<HashKey>),
    Null,
    Unkeyed,
}

/// The inner rows one outer row may join, in their order: every one, or those whose keys equal its own.
enum Candidates {
    All(std::ops::Range<usize>),
    Keyed(std::vec::IntoIter<usize>),
}

impl Iterator for Candidates {
    type Item = usize;

    fn next(&mut self) -> Option<usize> {
        match self {
            Candidates::All(range) => range.next(),
            Candidates::Keyed(indexes) => indexes.next(),
        }
    }
}

/// The rows of a statement's subqueries in expressions, with the statement's parameters in its session: one reading no column of the query around it computed once, when first asked for, as PostgreSQL computes an initplan or a hashed subplan once per execution, and kept in `kept`, which the subqueries inside a correlated one share; a correlated one computed each time with `outer` holding the values it reads.
#[derive(Debug)]
pub(crate) struct SublinkRows<'a> {
    pub(crate) parameters: &'a [Value],
    pub(crate) session: &'a Session,
    pub(crate) kept: &'a RefCell<HashMap<usize, Rc<Vec<Vec<Value>>>>>,
    pub(crate) outer: Vec<Value>,
    /// Set once the statement is cancelled, whatever thread computes its rows.
    pub(crate) cancelled: &'a AtomicBool,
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

    fn cancelled(&self) -> &AtomicBool {
        self.cancelled
    }
}

/// The rows `plan` answers with the statement's `parameters` in `session`, pulled one at a time as PostgreSQL's executor pulls them: each step computes a row only when the step above asks for it, so a `LIMIT` that has its rows, or a `LIMIT 0`, leaves later rows uncomputed and their errors unraised, and one row passes every filter and projection before the next is read; a sort and the set operations other than `UNION ALL` read every row of their inputs on their first pull, as PostgreSQL's do.
pub(crate) fn plan_rows<'a>(
    plan: &'a Plan,
    parameters: &'a [Value],
    session: &'a Session,
    sublinks: &'a dyn Sublinks,
) -> Rows<'a> {
    let mut rows: Rows<'a> = step_rows(plan, parameters, session, sublinks);
    Box::new(std::iter::from_fn(move || {
        match sublinks.cancelled().load(Ordering::Relaxed) {
            true => Some(Err(cancelled())),
            false => rows.next(),
        }
    }))
}

/// PostgreSQL's 57014 for a statement cancelled while it runs.
fn cancelled() -> EngineError {
    EngineError::new(QUERY_CANCELED, "canceling statement")
}

/// The rows of `plan`'s own step, its inputs' rows read through `plan_rows` and each expression it computes checking the cancel flag first, so a cancelled statement stops before any step computes another row or value, even over rows a step already holds.
fn step_rows<'a>(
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
        match sublinks.cancelled().load(Ordering::Relaxed) {
            true => Err(cancelled()),
            false => evaluate(bound, &inputs, session),
        }
    };
    let rows = move |plan: &'a Plan| plan_rows(plan, parameters, session, sublinks);
    match plan {
        Plan::OneRow => Box::new(std::iter::once(Ok(Vec::new()))),
        Plan::Table(table) => Box::new(table.rows.iter().cloned().map(Ok)),
        Plan::Product(left, right) => capped(nested_loop(rows(left), rows(right))),
        Plan::Filter(input, quals) if let Plan::Product(left, right) = &**input => {
            let keys: (Vec<Bound>, Vec<Bound>) = join_keys(quals, left.width());
            let keyless: bool = keys.0.is_empty();
            let joined: Rows<'a> = match keyless {
                true => limited(
                    nested_loop(rows(left), rows(right)),
                    MAX_JOINED_PAIRS,
                    TOO_MANY_JOINED_PAIRS,
                ),
                false => hash_join(rows(left), rows(right), keys, over),
            };
            let held: Rows<'a> = Box::new(joined.filter_map(move |row| match row {
                Ok(row) => match holds(quals, &row, &over) {
                    Ok(true) => Some(Ok(row)),
                    Ok(false) => None,
                    Err(error) => Some(Err(error)),
                },
                Err(error) => Some(Err(error)),
            }));
            match keyless {
                true => capped(held),
                false => held,
            }
        }
        Plan::Subquery(query, _) => rows(&query.plan),
        Plan::MetricScan(scan) => deferred(move || {
            let fetched = scan
                .view
                .source
                .rows(&scan.request(session, parameters)?, sublinks.cancelled())?;
            Ok(Box::new(
                fetched.map(move |values| Ok(view_row(scan, values?))),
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
            let tested: std::cell::Cell<usize> = std::cell::Cell::new(0);
            let holds_on = move |row: &[Value]| {
                tested.set(tested.get() + 1);
                match tested.get() > MAX_JOINED_PAIRS {
                    true => Err(EngineError::new(
                        FEATURE_NOT_SUPPORTED,
                        TOO_MANY_JOINED_PAIRS,
                    )),
                    false => holds(on, row, &over),
                }
            };
            let keys: (Vec<Bound>, Vec<Bound>) = join_keys(on, widths[0]);
            let keyless: bool = keys.0.is_empty();
            let joined: Rows<'a> = outer_join(
                (*side, widths),
                [rows(left), rows(right)],
                holds_on,
                (keys, over),
            );
            match keyless {
                true => capped(joined),
                false => joined,
            }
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
            Ok(Box::new(answered.into_iter()))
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
        Plan::RecursiveUnion(union) => recursive_rows(union, (parameters, session), sublinks),
        Plan::WorkTable(..) => Box::new(std::iter::once(Err(EngineError::new(
            FEATURE_NOT_SUPPORTED,
            UNANSWERED_STATEMENT,
        )))),
    }
}

/// The rows of the recursive query `union`, as PostgreSQL's `RecursiveUnion` answers them: its non-recursive term's, pulled one at a time, then each step of its recursive term over the rows the step before answered, computed whole on the first pull after them; without `ALL`, each row equal to one answered before is dropped. Refused with 54000 once it answers more than `MAX_RECURSIVE_ROWS`, since the engine keeps the rows its steps answered in memory, where PostgreSQL would run until the server stops it.
fn recursive_rows<'a>(
    union: &'a RecursiveUnion,
    (parameters, session): (&'a [Value], &'a Session),
    sublinks: &'a dyn Sublinks,
) -> Rows<'a> {
    let mut step: Rows<'a> = plan_rows(&union.non_recursive, parameters, session, sublinks);
    let mut answered: Answered = Answered {
        count: 0,
        hashed: union
            .types
            .iter()
            .all(|sql_type| HashClass::of(sql_type.pg_type).is_some()),
        keys: HashSet::new(),
        rows: Vec::new(),
    };
    let mut work_table: Vec<Vec<Value>> = Vec::new();
    Box::new(std::iter::from_fn(move || {
        loop {
            match step.next() {
                Some(Ok(row)) => match answered.first_time(union, &row, session) {
                    Ok(false) => {}
                    Ok(true) if answered.count > MAX_RECURSIVE_ROWS => {
                        return Some(Err(EngineError::new(
                            PROGRAM_LIMIT_EXCEEDED,
                            TOO_MANY_RECURSIVE_ROWS,
                        )));
                    }
                    Ok(true) => {
                        work_table.push(row.clone());
                        return Some(Ok(row));
                    }
                    Err(error) => return Some(Err(error)),
                },
                Some(Err(error)) => return Some(Err(error)),
                None if work_table.is_empty() => return None,
                None => {
                    let read: Plan = reading_work_table(union, std::mem::take(&mut work_table));
                    match plan_rows(&read, parameters, session, sublinks)
                        .collect::<Result<Vec<Vec<Value>>, EngineError>>()
                    {
                        Ok(rows) => step = Box::new(rows.into_iter().map(Ok)),
                        Err(error) => return Some(Err(error)),
                    }
                }
            }
        }
    }))
}

/// The rows a recursive query has answered: how many, and, unless it is a `UNION ALL`, each row's keys when every column's type has a `HashClass`, else each row.
struct Answered {
    count: usize,
    hashed: bool,
    keys: HashSet<Vec<Option<HashKey>>>,
    rows: Vec<Vec<Value>>,
}

impl Answered {
    /// Whether `row` is answered for the first time by the recursive query `union`, kept as answered when it is: always under `UNION ALL`, else unless it equals a row answered before, NULL equal to NULL.
    fn first_time(
        &mut self,
        union: &RecursiveUnion,
        row: &[Value],
        session: &Session,
    ) -> Result<bool, EngineError> {
        let first: bool = match (union.all, self.hashed) {
            (true, _) => true,
            (false, true) => self.keys.insert(row.iter().map(HashKey::of).collect()),
            (false, false) => {
                let mut first: bool = true;
                for before in &self.rows {
                    if same(&union.comparisons, before, row, session)? {
                        first = false;
                        break;
                    }
                }
                if first {
                    self.rows.push(row.to_vec());
                }
                first
            }
        };
        self.count += usize::from(first);
        Ok(first)
    }
}

/// The recursive term of `union`, reading `rows` where it reads its work table.
fn reading_work_table(union: &RecursiveUnion, rows: Vec<Vec<Value>>) -> Plan {
    let table: Arc<Table> = Arc::new(Table {
        columns: union
            .types
            .iter()
            .map(|sql_type| (String::new(), Some(*sql_type)))
            .collect(),
        rows,
    });
    replaced_work_table(union.recursive.clone(), (union.work_table, &table))
}

/// `plan` with each read of the work table numbered `work_table` reading `table` instead.
fn replaced_work_table(mut plan: Plan, (work_table, table): (usize, &Arc<Table>)) -> Plan {
    if matches!(&plan, Plan::WorkTable(read, _) if *read == work_table) {
        return Plan::Table(Arc::clone(table));
    }
    for input in plan.inputs_mut() {
        let read: Plan = std::mem::replace(input, Plan::OneRow);
        *input = replaced_work_table(read, (work_table, table));
    }
    plan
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

/// Every `outer` row joined with every `inner` row, as PostgreSQL's nested loop over a materialized inner side joins them: the inner side is read a row at a time as the first outer row's joins are pulled, and kept for the outer rows after it; every outer row is read even when the inner side has none, and every inner row (`drained`) when the outer side has none.
fn nested_loop<'a>(mut outer: Rows<'a>, inner: Rows<'a>) -> Rows<'a> {
    let mut inner: Option<Rows<'a>> = Some(inner);
    let mut kept: Vec<Vec<Value>> = Vec::new();
    let mut current: Option<Vec<Value>> = None;
    let mut position: usize = 0;
    Box::new(std::iter::from_fn(move || {
        loop {
            let Some(left) = &current else {
                match outer.next() {
                    Some(Ok(row)) => current = Some(row),
                    Some(Err(error)) => return Some(Err(error)),
                    None => return inner.take().and_then(drained),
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

/// The first error reading every row of `inner`, an inner join's inner side under an outer side of no rows, which PostgreSQL may still scan, as a hash join builds its table first, computing that side's conditions on each row.
fn drained(inner: Rows<'_>) -> Option<Result<Vec<Value>, EngineError>> {
    inner.filter_map(Result::err).map(Err).next()
}

/// A join's `rows`, refused with 0A000 once they pass `MAX_PRODUCT_ROWS`, since a product no condition narrows grows as the product of its sides' rows.
fn capped(rows: Rows<'_>) -> Rows<'_> {
    limited(rows, MAX_PRODUCT_ROWS, TOO_MANY_JOINED_ROWS)
}

/// `rows`, refused with 0A000 and `message` once they pass `limit`.
fn limited<'a>(rows: Rows<'a>, limit: usize, message: &'static str) -> Rows<'a> {
    Box::new(
        rows.enumerate()
            .map(move |(index, row)| match index < limit {
                true => row,
                false => Err(EngineError::new(FEATURE_NOT_SUPPORTED, message)),
            }),
    )
}

/// An outer join on `side` of the `sides`' rows, of `widths` columns each: each row of the outer side, the right for a right join and else the left, joined with every row of the inner side `holds_on` holds for, over the left's columns then the right's, or, matching none, with NULLs for the inner's columns; for a full join, then each inner row no outer row matched, with NULLs for the outer's. When `ON` holds equalities `join_keys` takes, an outer row tries only the inner rows whose keys, computed by `over`, equal its own, in their order, since no other satisfies it. The inner side is read whole on the first pull, after the outer side's first row but for a full join: with no outer row, a left or right join reads nothing of the inner side, as PostgreSQL's joins never scan it.
fn outer_join<'a>(
    (side, widths): (JoinSide, [usize; 2]),
    [left, right]: [Rows<'a>; 2],
    holds_on: impl Fn(&[Value]) -> Result<bool, EngineError> + 'a,
    ((left_keys, right_keys), over): (
        (Vec<Bound>, Vec<Bound>),
        impl Fn(&Bound, &[Value]) -> Result<Value, EngineError> + 'a,
    ),
) -> Rows<'a> {
    let swapped: bool = side == JoinSide::Right;
    let (outer_keys, inner_keys): (Vec<Bound>, Vec<Bound>) = match swapped {
        true => (right_keys, left_keys),
        false => (left_keys, right_keys),
    };
    let mut table: Option<KeyedRows> = None;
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
    let mut current: Option<(Vec<Value>, Candidates, bool)> = None;
    let mut unmatched: usize = 0;
    let mut outer_done: bool = false;
    let mut first: Option<Vec<Value>> = None;
    Box::new(std::iter::from_fn(move || {
        loop {
            if inner.is_some() && !full {
                match outer.next() {
                    None => return None,
                    Some(Err(error)) => return Some(Err(error)),
                    Some(Ok(row)) => first = Some(row),
                }
            }
            if let Some(rows) = inner.take() {
                match rows.collect::<Result<Vec<_>, _>>() {
                    Ok(rows) => {
                        matched = vec![false; rows.len()];
                        kept = rows;
                    }
                    Err(error) => return Some(Err(error)),
                }
                if !inner_keys.is_empty() {
                    match keyed_rows(&kept, &inner_keys, &over) {
                        Ok(keyed) => table = keyed,
                        Err(error) => return Some(Err(error)),
                    }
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
            let Some((row, candidates, found)) = &mut current else {
                let next: Option<Result<Vec<Value>, EngineError>> = match first.take() {
                    Some(row) => Some(Ok(row)),
                    None => outer.next(),
                };
                match next {
                    Some(Ok(row)) => {
                        let key: RowKey = match outer_keys.is_empty() {
                            true => RowKey::Unkeyed,
                            false => match row_key(&row, &outer_keys, &over) {
                                Ok(key) => key,
                                Err(error) => return Some(Err(error)),
                            },
                        };
                        let candidates: Candidates = candidates_of(table.as_ref(), key, kept.len());
                        current = Some((row, candidates, false));
                    }
                    Some(Err(error)) => return Some(Err(error)),
                    None => outer_done = true,
                }
                continue;
            };
            for index in candidates.by_ref() {
                let joined: Vec<Value> = pair(row, &kept[index]);
                match holds_on(&joined) {
                    Ok(true) => {
                        *found = true;
                        matched[index] = true;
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

/// The key expressions of the equalities among a join's `quals` a hash join may key on (`Bound::hash_sides`): those over the left side's `left_width` columns, then those over the right side's own.
fn join_keys(quals: &[Bound], left_width: usize) -> (Vec<Bound>, Vec<Bound>) {
    quals
        .iter()
        .filter_map(|qual| qual.hash_sides(left_width))
        .unzip()
}

/// The keys `keys` compute over `row`.
fn row_key(
    row: &[Value],
    keys: &[Bound],
    over: &impl Fn(&Bound, &[Value]) -> Result<Value, EngineError>,
) -> Result<RowKey, EngineError> {
    let mut key: Vec<HashKey> = Vec::with_capacity(keys.len());
    for bound in keys {
        let value: Value = over(bound, row)?;
        if value == Value::Null {
            return Ok(RowKey::Null);
        }
        match HashKey::of(&value) {
            Some(each) => key.push(each),
            None => return Ok(RowKey::Unkeyed),
        }
    }
    Ok(RowKey::Found(key))
}

/// `rows` by the keys `keys` compute over each, those with a NULL key left out; none when a key is a value no `HashKey` holds, so every row is tried.
fn keyed_rows(
    rows: &[Vec<Value>],
    keys: &[Bound],
    over: &impl Fn(&Bound, &[Value]) -> Result<Value, EngineError>,
) -> Result<Option<KeyedRows>, EngineError> {
    let mut table: KeyedRows = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        match row_key(row, keys, over)? {
            RowKey::Found(key) => table.entry(key).or_default().push(index),
            RowKey::Null => {}
            RowKey::Unkeyed => return Ok(None),
        }
    }
    Ok(Some(table))
}

/// The inner rows an outer row of `key` may join: none for a NULL key, those `table` holds for its key, else all `count`.
fn candidates_of(table: Option<&KeyedRows>, key: RowKey, count: usize) -> Candidates {
    match (table, key) {
        (_, RowKey::Null) => Candidates::Keyed(Vec::new().into_iter()),
        (Some(table), RowKey::Found(key)) => {
            Candidates::Keyed(table.get(&key).cloned().unwrap_or_default().into_iter())
        }
        _ => Candidates::All(0..count),
    }
}

/// Every `outer` row joined with the `inner` rows whose keys equal its own, as `nested_loop` joins them but trying only those, in its order: `keys` holds the key expressions over the outer side's columns, then over the inner side's own, which `join_keys` takes from equalities the rows must satisfy. The inner side is read whole once there is an outer row, or once the outer side ends with none (`drained`).
fn hash_join<'a>(
    mut outer: Rows<'a>,
    inner: Rows<'a>,
    (outer_keys, inner_keys): (Vec<Bound>, Vec<Bound>),
    over: impl Fn(&Bound, &[Value]) -> Result<Value, EngineError> + 'a,
) -> Rows<'a> {
    let mut inner: Option<Rows<'a>> = Some(inner);
    let mut kept: Vec<Vec<Value>> = Vec::new();
    let mut table: Option<KeyedRows> = None;
    let mut current: Option<(Vec<Value>, Candidates)> = None;
    Box::new(std::iter::from_fn(move || {
        loop {
            if let Some((left, candidates)) = &mut current {
                if let Some(index) = candidates.next() {
                    return Some(Ok(left.iter().chain(&kept[index]).cloned().collect()));
                }
                current = None;
            }
            let row: Vec<Value> = match outer.next() {
                Some(Ok(row)) => row,
                Some(Err(error)) => return Some(Err(error)),
                None => return inner.take().and_then(drained),
            };
            if let Some(rows) = inner.take() {
                match rows.collect::<Result<Vec<_>, _>>() {
                    Ok(rows) => kept = rows,
                    Err(error) => return Some(Err(error)),
                }
                match keyed_rows(&kept, &inner_keys, &over) {
                    Ok(keyed) => table = keyed,
                    Err(error) => return Some(Err(error)),
                }
            }
            let key: RowKey = match row_key(&row, &outer_keys, &over) {
                Ok(key) => key,
                Err(error) => return Some(Err(error)),
            };
            current = Some((row, candidates_of(table.as_ref(), key, kept.len())));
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

/// `values`, one row of `scan`'s metric query, its grouped dimensions' values then its metrics', placed in the view's columns, each grouped dimension in every column the query reads it as, the view's row count and row ranges in the slots past its columns, NULL in the rest.
fn view_row(scan: &MetricScan, values: Vec<Value>) -> Vec<Value> {
    let mut row: Vec<Value> = vec![Value::Null; scan.view.width()];
    let groups: usize = scan.group_columns.len();
    for (position, value) in values.into_iter().enumerate() {
        let columns: Vec<usize> = match scan.group_columns.get(position) {
            Some(columns) => columns.clone(),
            None => scan
                .request
                .metrics
                .get(position - groups)
                .and_then(|name| {
                    scan.view.slot(name).or_else(|| {
                        scan.view
                            .columns
                            .iter()
                            .position(|(column, _)| column == name)
                    })
                })
                .into_iter()
                .collect(),
        };
        for column in columns {
            row[column] = value.clone();
        }
    }
    row
}
