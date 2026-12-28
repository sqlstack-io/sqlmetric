//! A `SELECT`'s window functions planned as PostgreSQL 17 plans them: the expressions they read computed once below them, one window step per distinct window in `select_active_windows`' order, and the output columns computed above them.

use std::cmp::Ordering;

use crate::bind::_helpers::relations::queries::column;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::models::{
    Binder, Bound, Expr, FrameBound, FrameKind, Plan, SortKey, Unbound, Window, WindowCall,
    WindowClause, WindowFunction,
};
use crate::constants::ONE_WINDOW_STEP;
use crate::values::models::{PgType, SqlType, Value};

/// Whether `call` can raise an error from the value of an argument it reads per row or per partition: `ntile` or `nth_value` with a count that is not a positive constant.
fn count_can_fail(call: &WindowCall) -> bool {
    match call.function {
        WindowFunction::Ntile => !positive(&call.args[0]),
        WindowFunction::NthValue => !positive(&call.args[1]),
        _ => false,
    }
}

/// Whether `bound` is a constant above zero or NULL.
fn positive(bound: &Bound) -> bool {
    match &bound.expr {
        Expr::Constant(Value::Int4(count)) => *count > 0,
        Expr::Constant(Value::Null) => true,
        _ => false,
    }
}

/// Whether a frame offset of `call` can fail, or the `in_range` test it makes: a `RANGE` offset over a date, timestamp or interval, whose sum can pass the type's range.
fn offsets_fail(call: &WindowCall) -> bool {
    let temporal: bool = matches!(call.window.frame.kind, FrameKind::Range)
        && call.window.order.first().is_some_and(|(key, _, _)| {
            matches!(
                key.sql_type.pg_type,
                PgType::Date | PgType::Timestamp | PgType::TimestampTz | PgType::Interval
            )
        });
    for bound in [&call.window.frame.start, &call.window.frame.end] {
        if let FrameBound::Preceding(offset) | FrameBound::Following(offset) = bound
            && (temporal || fallible(offset))
        {
            return true;
        }
    }
    false
}

/// `bound` reading, for each `(index, at)` of `moved`, column `at` where it read column `index`.
fn rebased(bound: &Bound, moved: &[(usize, usize)]) -> Bound {
    match bound.expr {
        Expr::Column(index) => {
            let at: usize = moved
                .iter()
                .find(|(from, _)| *from == index)
                .map_or(index, |(_, at)| *at);
            column(at, bound.sql_type)
        }
        _ => bound.mapped(&|child| rebased(child, moved)),
    }
}

/// Whether `bound` has a subquery.
pub(crate) fn has_sublink(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .any(|each| matches!(each.expr, Expr::Sublink(_)))
}

/// Whether `bound` calls a window function.
pub(crate) fn calls_window(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .any(|each| matches!(each.expr, Expr::Window(_)))
}

/// One sort item of a window, as `common_prefix_cmp` compares them: the number PostgreSQL gives its expression's target entry, whether it sorts descending, and whether it puts NULLs first.
type SortItem = (usize, bool, bool);

/// How two windows' sort items order their steps, as `common_prefix_cmp` orders them: the first differing item decides, a higher entry number first, then a descending one, then NULLs first; else the window with more items first.
fn common_prefix(left: &[SortItem], right: &[SortItem]) -> Ordering {
    for ((left_ref, left_descending, left_nulls), (right_ref, right_descending, right_nulls)) in
        left.iter().zip(right)
    {
        let ordering: Ordering = right_ref
            .cmp(left_ref)
            .then(right_descending.cmp(left_descending))
            .then(right_nulls.cmp(left_nulls));
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    right.len().cmp(&left.len())
}

/// `bound`, over the select's row, with each window call replaced by its column among `calls`' results, which follow `width` columns, and each column read by its index among `reads`.
fn upper(bound: &Bound, reads: &[(usize, SqlType)], calls: &[WindowCall], width: usize) -> Bound {
    match &bound.expr {
        Expr::Window(call) => {
            let index: usize = calls.iter().position(|each| each == &**call).unwrap_or(0);
            column(width + index, bound.sql_type)
        }
        Expr::Column(index) => {
            let position: Option<usize> = reads.iter().position(|(each, _)| each == index);
            column(position.unwrap_or(0), bound.sql_type)
        }
        _ => bound.mapped(&|child| upper(child, reads, calls, width)),
    }
}

/// The columns `bound` reads outside window calls, each with its type, in the order it reads them.
fn column_reads(bound: &Bound) -> Vec<(usize, SqlType)> {
    match &bound.expr {
        Expr::Window(_) => Vec::new(),
        Expr::Column(index) => vec![(*index, bound.sql_type)],
        _ => bound
            .children()
            .into_iter()
            .flat_map(column_reads)
            .collect(),
    }
}

/// The number PostgreSQL's parse analysis gives `expr`'s target entry, among `entries` in the order it numbers them.
fn entry(entries: &[Bound], expr: &Bound) -> usize {
    entries
        .iter()
        .position(|each| each == expr)
        .unwrap_or(entries.len())
        + 1
}

/// How `window` sorts its partition item `expr`, as PostgreSQL's `transformGroupClause` gives a `PARTITION BY` item the sort of the first `ORDER BY` item of the same expression: that item's direction and NULLs, else ascending with NULLs last.
fn partition_direction(window: &Window, expr: &Bound) -> (bool, bool) {
    window
        .order
        .iter()
        .find(|(key, ..)| key == expr)
        .map_or((false, false), |(_, descending, nulls_first)| {
            (*descending, *nulls_first)
        })
}

/// The sort items of `window`: its partition items, sorted as `partition_direction` says, then its order items not among them, numbered by `entries`.
fn sort_items(window: &Window, entries: &[Bound]) -> Vec<SortItem> {
    let mut items: Vec<SortItem> = Vec::new();
    for expr in &window.partition {
        let (descending, nulls_first): (bool, bool) = partition_direction(window, expr);
        items.push((entry(entries, expr), descending, nulls_first));
    }
    for (expr, descending, nulls_first) in &window.order {
        let item: SortItem = (entry(entries, expr), *descending, *nulls_first);
        if !items.contains(&item) {
            items.push(item);
        }
    }
    items
}

/// What `call` computes per row it reads: an aggregate's arguments and `FILTER`, or the function's arguments.
fn read_per_row(call: &WindowCall) -> Vec<&Bound> {
    match &call.function {
        WindowFunction::Aggregate(aggregate) => {
            aggregate.args.iter().chain(&aggregate.filter).collect()
        }
        _ => call.args.iter().collect(),
    }
}

impl Binder<'_> {
    /// `plan`, a `SELECT`'s projection of its output columns over its rows, with the window function calls they make computed between them, as PostgreSQL's planner stacks a `WindowAgg` per active window: a projection of every column the output reads outside a call and every expression a call reads, then each window's step, ordered as `common_prefix_cmp` orders them from the target entry numbers its `ORDER BY` and `DISTINCT` items, the output columns at `ordered`, take first, then the projection of the output columns over their results. A call's argument that can fail is computed by its step only for the rows the call reads, as PostgreSQL computes it; when several can fail, the engine raises the error of the first failing one it computes. Under a row limit, a call whose argument, count or frame offset can fail is refused, as `window_refusals` says.
    pub(crate) fn windowed(&mut self, plan: Plan, ordered: &[usize]) -> Result<Plan, Unbound> {
        let (input, outputs): (Box<Plan>, Vec<Bound>) = match plan {
            Plan::Project(input, outputs) if outputs.iter().any(calls_window) => (input, outputs),
            other => return Ok(other),
        };
        let mut calls: Vec<WindowCall> = Vec::new();
        let mut reads: Vec<(usize, SqlType)> = Vec::new();
        for output in &outputs {
            for read in column_reads(output) {
                if !reads.iter().any(|(each, _)| *each == read.0) {
                    reads.push(read);
                }
            }
            for each in output.descendants() {
                if let Expr::Window(call) = &each.expr
                    && !calls.contains(call)
                {
                    calls.push((**call).clone());
                }
            }
        }
        let mut lower: Vec<Bound> = reads
            .iter()
            .map(|(index, sql_type)| column(*index, *sql_type))
            .collect();
        let mut windows: Vec<Window> = Vec::new();
        for call in &calls {
            if !windows.contains(&call.window) {
                windows.push(call.window.clone());
            }
        }
        let mut entries: Vec<Bound> = ordered
            .iter()
            .map(|index| outputs[*index].clone())
            .collect();
        for window in &windows {
            for expr in window
                .order
                .iter()
                .map(|(expr, ..)| expr)
                .chain(&window.partition)
            {
                if !entries.contains(expr) {
                    entries.push(expr.clone());
                }
            }
        }
        let items: Vec<Vec<SortItem>> = windows
            .iter()
            .map(|window| sort_items(window, &entries))
            .collect();
        let mut steps: Vec<usize> = (0..windows.len()).collect();
        steps.sort_by(|left, right| common_prefix(&items[*left], &items[*right]));
        let mut clauses: Vec<WindowClause> = Vec::new();
        let mut stacked: Vec<WindowCall> = Vec::new();
        for step in steps {
            let window: &Window = &windows[step];
            let mut lowered = |bound: &Bound| -> Bound {
                let index: usize = match lower.iter().position(|each| each == bound) {
                    Some(index) => index,
                    None => {
                        lower.push(bound.clone());
                        lower.len() - 1
                    }
                };
                column(index, bound.sql_type)
            };
            let partition: Vec<Bound> = window.partition.iter().map(&mut lowered).collect();
            let mut keys: Vec<(Bound, bool, bool)> = Vec::new();
            for (expr, descending, nulls_first) in &window.order {
                keys.push((lowered(expr), *descending, *nulls_first));
            }
            let mut deferred = |bound: &Bound| -> Bound {
                if !fallible(bound) || has_sublink(bound) {
                    return lowered(bound);
                }
                let mut moved: Vec<(usize, usize)> = Vec::new();
                for each in bound.descendants() {
                    if let Expr::Column(index) = each.expr
                        && let Expr::Column(at) = lowered(each).expr
                    {
                        moved.push((index, at));
                    }
                }
                rebased(bound, &moved)
            };
            let mut clause_calls: Vec<WindowCall> = Vec::new();
            for call in calls.iter().filter(|call| call.window == *window) {
                let function: WindowFunction = match &call.function {
                    WindowFunction::Aggregate(aggregate) => {
                        let mut aggregate = aggregate.clone();
                        aggregate.args = aggregate.args.iter().map(&mut deferred).collect();
                        aggregate.filter = aggregate.filter.as_ref().map(&mut deferred);
                        WindowFunction::Aggregate(aggregate)
                    }
                    other => other.clone(),
                };
                clause_calls.push(WindowCall {
                    function,
                    args: call.args.iter().map(&mut deferred).collect(),
                    window: Window {
                        partition: partition.clone(),
                        order: keys.clone(),
                        frame: call.window.frame.clone(),
                    },
                });
                stacked.push(call.clone());
            }
            let mut partition_keys: Vec<SortKey> = Vec::with_capacity(partition.len());
            for (key, expr) in partition.iter().zip(&window.partition) {
                let (descending, nulls_first): (bool, bool) = partition_direction(window, expr);
                partition_keys.push(SortKey {
                    comparison: self.column_comparison(key)?,
                    descending,
                    nulls_first,
                });
            }
            let mut order_keys: Vec<SortKey> = Vec::with_capacity(keys.len());
            for (key, descending, nulls_first) in &keys {
                order_keys.push(SortKey {
                    comparison: self.column_comparison(key)?,
                    descending: *descending,
                    nulls_first: *nulls_first,
                });
            }
            clauses.push(WindowClause {
                partition: partition_keys,
                order: order_keys,
                frame: window.frame.clone(),
                calls: clause_calls,
                lazy: false,
            });
        }
        self.window_refusals(&calls);
        let lower_width: usize = lower.len();
        let mut plan: Plan = Plan::Project(input, lower);
        for clause in clauses {
            plan = Plan::Window(Box::new(plan), Box::new(clause));
        }
        let outputs: Vec<Bound> = outputs
            .iter()
            .map(|output| upper(output, &reads, &stacked, lower_width))
            .collect();
        Ok(Plan::Project(Box::new(plan), outputs))
    }

    /// Refuses the statement when a window function call's argument both can fail and has a subquery, which the engine computes below the window steps for every row while PostgreSQL computes it only for the rows the call reads; a row limit anywhere is refused when a call's count or frame offset can fail, since PostgreSQL's window steps compute one row at a time and stop at the limit, while the engine computes each partition whole; an argument that can fail sets `window_risk`, which `bind_select` answers only for a window step its row limit reads row by row.
    fn window_refusals(&mut self, calls: &[WindowCall]) {
        if calls
            .iter()
            .flat_map(read_per_row)
            .any(|each| fallible(each) && has_sublink(each))
        {
            self.declined = true;
        }
        if calls.iter().flat_map(read_per_row).any(fallible) {
            self.window_risk = true;
        }
        if calls
            .iter()
            .any(|call| count_can_fail(call) || offsets_fail(call))
        {
            self.cut_risk = true;
        }
    }

    /// The `<` comparison of `key`, a reference to a column, over that column.
    fn column_comparison(
        &mut self,
        key: &Bound,
    ) -> Result<crate::bind::models::Comparison, Unbound> {
        let mut comparison = self.comparisons(&[key.sql_type])?.remove(0);
        if let Expr::Column(index) = key.expr {
            comparison.column = index;
        }
        Ok(comparison)
    }
}

/// For each output column of `plan`, a subquery's, when its `SELECT` computes window functions: whether it is a partition key of every window, so PostgreSQL pushes a condition reading only such columns into it, and whether it reads a window function's result, which PostgreSQL may turn a condition on into the window step's run condition, stopping it early; `None` for a query without window functions.
pub(crate) fn window_outputs(plan: &Plan) -> Option<Vec<(bool, bool)>> {
    let (targets, windows): (&[Bound], &Plan) = match plan {
        Plan::Project(input, targets) if matches!(**input, Plan::Window(..)) => (targets, input),
        Plan::Project(input, _)
        | Plan::Sort(input, _)
        | Plan::Unique(input, _)
        | Plan::Limit(input, ..) => {
            return window_outputs(input);
        }
        _ => return None,
    };
    let mut partitions: Vec<Vec<usize>> = Vec::new();
    let mut step: &Plan = windows;
    while let Plan::Window(input, clause) = step {
        partitions.push(
            clause
                .partition
                .iter()
                .map(|each| each.comparison.column)
                .collect(),
        );
        step = input;
    }
    let width: usize = step.width();
    let mut outputs: Vec<(bool, bool)> = Vec::with_capacity(targets.len());
    for target in targets {
        let key: bool = match target.expr {
            Expr::Column(index) => partitions.iter().all(|keys| keys.contains(&index)),
            _ => false,
        };
        let result: bool = target.columns().iter().any(|column| *column >= width);
        outputs.push((key, result));
    }
    Some(outputs)
}

/// `plan`, a statement's whose window function call's argument can fail under a row limit, with its window step made lazy (`lazy_window`); refused when the statement computes another window step, or when its row limit does not read that step row by row.
pub(crate) fn limited_window(plan: Plan) -> Result<Plan, Unbound> {
    if window_steps(&plan) != ONE_WINDOW_STEP {
        return Err(Unbound::Unsupported);
    }
    lazy_window(plan).ok_or(Unbound::Unsupported)
}

/// How many window steps `plan` computes, those of its subqueries in expressions included.
fn window_steps(plan: &Plan) -> usize {
    let (_, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    let own: usize = usize::from(matches!(plan, Plan::Window(..)));
    let sublinks: usize = plan
        .expressions()
        .into_iter()
        .filter_map(|each| match &each.expr {
            Expr::Sublink(sublink) => Some(window_steps(&sublink.query.plan)),
            _ => None,
        })
        .sum();
    let below: usize = inputs.into_iter().map(window_steps).sum();
    own + sublinks + below
}

/// `plan` with its window step made lazy when `plan` is a row limit, perhaps under projections, reading that step's rows through projections alone, so the limit stops the step's rows as PostgreSQL's `Limit` stops its `WindowAgg`; none otherwise, as when a sort reads every row of the step first.
fn lazy_window(plan: Plan) -> Option<Plan> {
    match plan {
        Plan::Project(input, columns) => {
            Some(Plan::Project(Box::new(lazy_window(*input)?), columns))
        }
        Plan::Limit(input, offset, count) => Some(Plan::Limit(
            Box::new(lazy_projected(*input)?),
            offset,
            count,
        )),
        _ => None,
    }
}

/// `plan`, projections over a window step, with that step made lazy; none for any other plan.
fn lazy_projected(plan: Plan) -> Option<Plan> {
    match plan {
        Plan::Project(input, columns) => {
            Some(Plan::Project(Box::new(lazy_projected(*input)?), columns))
        }
        Plan::Window(input, clause) => Some(Plan::Window(
            input,
            Box::new(WindowClause {
                lazy: true,
                ..*clause
            }),
        )),
        _ => None,
    }
}
