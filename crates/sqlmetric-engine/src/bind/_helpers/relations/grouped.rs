//! A grouped `SELECT` bound as PostgreSQL 17 binds and plans it: `GROUP BY` items resolved, every column read outside an aggregate checked against them, `HAVING` conditions without aggregates moved into `WHERE`, and the plan that groups the rows, computes the aggregates once per group and filters the groups.

use std::cell::RefCell;

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::queries::models::Select;

use crate::bind::_helpers::relations::flatten::{by_cost, equivalence};
use crate::bind::_helpers::relations::ordering::{output_position, position};
use crate::bind::_helpers::relations::queries::{column, conjuncts};
use crate::bind::_helpers::scalars::aggregate_calls::grouping_error;
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::costs::{fallible, transition_can_fail};
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{
    Aggregate, AggregateContext, Binder, Bound, Comparison, Expr, Flat, Grouping, Plan, QueryFolds,
    ScopeColumn, SortKey, Source, Unbound,
};
use crate::constants::{AMBIGUOUS_COLUMN, GROUP_BY_CLAUSE};
use crate::errors::EngineError;
use crate::values::models::{PgType, SqlType};

/// A grouped `SELECT`'s rows before its `DISTINCT`, sort and limits: the plan computing its output columns, the expressions PostgreSQL folds for it, and which output columns are grouping expressions, which PostgreSQL never drops when an outer query reads none.
pub(crate) struct Grouped {
    pub(crate) plan: Plan,
    pub(crate) folds: QueryFolds,
    pub(crate) grouping_outputs: Vec<usize>,
}

/// The keys an aggregate with `DISTINCT` or `ORDER BY` sorts its rows by, each the expression over the input row it reads, as PostgreSQL 17's `make_pathkeys_for_sortclauses` gives them: a key repeating an earlier one's expression, or reading no column, which PostgreSQL finds redundant, left out.
fn aggregate_keys(aggregate: &Aggregate) -> Vec<(Bound, SortKey)> {
    let mut keys: Vec<(Bound, SortKey)> = Vec::with_capacity(aggregate.order.len());
    for key in &aggregate.order {
        let column: usize = key.comparison.column;
        let expr: &Bound = match column.checked_sub(aggregate.args.len()) {
            None => &aggregate.args[column],
            Some(place) => &aggregate.order_exprs[place],
        };
        let constant: bool = expr.columns().is_empty() && !expr.volatile();
        if !constant && keys.iter().all(|(earlier, _)| earlier != expr) {
            keys.push((expr.clone(), key.clone()));
        }
    }
    keys
}

/// Whether no key of `keys` calls a volatile function, which would make its aggregate sort its own rows.
fn stable(keys: &[(Bound, SortKey)]) -> bool {
    keys.iter().all(|(expr, _)| !expr.volatile())
}

/// The keys PostgreSQL 17 sorts an aggregation's input rows by, as `adjust_group_pathkeys_for_groupagg` picks them: the first aggregate's with `DISTINCT` or `ORDER BY`, replaced by a later one's that extend them and kept for each later one they extend, a key matching another by its expression, direction and NULLs' place, then the same over the aggregates left, the set that suits the most aggregates kept; an aggregate with a volatile key sorts its own rows. Every aggregate then reads its rows in that order, as PostgreSQL never hashes such an aggregation.
fn presorted_keys(aggregates: &[Aggregate]) -> Vec<(Bound, SortKey)> {
    let same = |(left, left_key): &(Bound, SortKey), (right, right_key): &(Bound, SortKey)| {
        left == right
            && left_key.descending == right_key.descending
            && left_key.nulls_first == right_key.nulls_first
            && left_key.comparison.less == right_key.comparison.less
    };
    let extends = |longer: &[(Bound, SortKey)], shorter: &[(Bound, SortKey)]| {
        longer.len() >= shorter.len()
            && longer
                .iter()
                .zip(shorter)
                .all(|(long, short)| same(long, short))
    };
    let mut left: Vec<Vec<(Bound, SortKey)>> = aggregates
        .iter()
        .filter(|aggregate| !aggregate.order.is_empty())
        .map(aggregate_keys)
        .filter(|keys| stable(keys))
        .collect();
    let (mut best, mut most): (Vec<(Bound, SortKey)>, usize) = (Vec::new(), 0);
    while left.len() > most {
        let mut current: Vec<(Bound, SortKey)> = left[0].clone();
        let mut suited: Vec<bool> = vec![false; left.len()];
        for (index, keys) in left.iter().enumerate() {
            if extends(keys, &current) {
                current = keys.clone();
                suited[index] = true;
            } else if extends(&current, keys) {
                suited[index] = true;
            }
        }
        let count: usize = suited.iter().filter(|each| **each).count();
        let mut place = 0;
        left.retain(|_| {
            place += 1;
            !suited[place - 1]
        });
        if count > most {
            (best, most) = (current, count);
        }
    }
    best
}

/// `input`'s rows, each followed by the values of `keys`' expressions, sorted by them, which `reads` read the columns of; a column nothing reads keeps an untyped stand-in type.
fn sorted_input(input: Plan, reads: &[Bound], keys: Vec<(Bound, SortKey)>) -> Plan {
    let width: usize = input.width();
    let mut types: Vec<SqlType> = vec![plain(PgType::Unknown); width];
    for read in reads.iter().flat_map(Bound::descendants) {
        if let Expr::Column(index) = read.expr
            && index < width
        {
            types[index] = read.sql_type;
        }
    }
    let mut targets: Vec<Bound> = types
        .into_iter()
        .enumerate()
        .map(|(index, sql_type)| column(index, sql_type))
        .collect();
    let mut sort: Vec<SortKey> = Vec::with_capacity(keys.len());
    for (place, (expr, key)) in keys.into_iter().enumerate() {
        targets.push(expr);
        sort.push(SortKey {
            comparison: Comparison {
                column: width + place,
                ..key.comparison
            },
            ..key
        });
    }
    Plan::Sort(Box::new(Plan::Project(Box::new(input), targets)), sort)
}

/// Whether `bound` calls an aggregate.
pub(crate) fn calls_aggregate(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .any(|each| matches!(each.expr, Expr::Aggregate(_)))
}

/// The columns of `scope` as a grouped query's expressions read them, as PostgreSQL's parse analysis does: each a reference to itself by its index, and a column a join merged the expression over the columns of its sides it reads, as `flatten_join_alias_vars` expands it.
pub(crate) fn var_scope(scope: &[ScopeColumn]) -> Vec<ScopeColumn> {
    scope
        .iter()
        .enumerate()
        .map(|(index, each)| ScopeColumn {
            expr: match each.merged {
                false => column(index, each.expr.sql_type),
                true => over_sides(&each.expr, scope),
            },
            ..each.clone()
        })
        .collect()
}

/// `expr`, a merged column's expression, with each part a merged side's column computes replaced with a reference to that column.
fn over_sides(expr: &Bound, scope: &[ScopeColumn]) -> Bound {
    match scope
        .iter()
        .position(|each| each.qualified_only && each.expr == *expr)
    {
        Some(index) => column(index, expr.sql_type),
        None => expr.mapped(&|child| over_sides(child, scope)),
    }
}

/// `bound`, over references to the columns of `scope`, with each reference replaced by what the column computes.
fn substituted(bound: &Bound, scope: &[ScopeColumn]) -> Bound {
    match bound.expr {
        Expr::Column(index) => scope[index].expr.clone(),
        _ => bound.mapped(&|child| substituted(child, scope)),
    }
}

impl Binder<'_> {
    /// The `GROUP BY` items of `select`, over the columns in scope, as PostgreSQL resolves them: an unqualified name of a `FROM` column reads it, else names the one output column of `names` it is, refused with 42702 when several differ; an integer constant names an output column by position, refused with 42P10 when there is none; anything else is an expression, in which an aggregate is refused with 42803, as it is in an output column an item names. An item already listed is dropped.
    pub(crate) fn bind_groups(
        &mut self,
        select: &Select,
        names: &[String],
        targets: &[Bound],
    ) -> Result<Vec<Bound>, Unbound> {
        let Some(group_by) = &select.group_by else {
            return Ok(Vec::new());
        };
        if group_by.all.is_some() || group_by.totals || group_by.with_modifier {
            return Err(Unbound::Unsupported);
        }
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused(GROUP_BY_CLAUSE);
        let mut groups: Vec<Bound> = Vec::new();
        for item in &group_by.expressions {
            let bound: Result<Bound, Unbound> = self.group_item(item, names, targets);
            let bound: Bound = match bound {
                Ok(bound) => bound,
                Err(failure) => {
                    self.aggregates = context;
                    return Err(failure);
                }
            };
            if calls_aggregate(&bound) {
                self.aggregates = context;
                return Err(grouping_error(
                    "aggregate functions are not allowed in GROUP BY",
                ));
            }
            let bound: Bound = match bound.sql_type.pg_type {
                PgType::Unknown => self.cast_to(bound, plain(PgType::Text))?,
                _ => bound,
            };
            if bound
                .descendants()
                .iter()
                .any(|each| matches!(&each.expr, Expr::Sublink(_)))
            {
                self.aggregates = context;
                return Err(Unbound::Unsupported);
            }
            if !groups.contains(&bound) {
                groups.push(bound);
            }
        }
        self.aggregates = context;
        Ok(groups)
    }

    /// The expression one `GROUP BY` item groups by.
    fn group_item(
        &mut self,
        item: &Expression,
        names: &[String],
        targets: &[Bound],
    ) -> Result<Bound, Unbound> {
        if let Expression::Column(reference) = item
            && reference.table.is_none()
            && !reference.join_mark
            && reference.position.is_none()
        {
            let name: String = identifier_name(&reference.name);
            let in_from: bool = self
                .scope
                .iter()
                .any(|each| !each.qualified_only && each.name == name);
            if !in_from {
                let named: Vec<&Bound> = names
                    .iter()
                    .zip(targets)
                    .filter(|(each, _)| **each == name)
                    .map(|(_, target)| target)
                    .collect();
                match named.as_slice() {
                    [] => {}
                    [first, rest @ ..] if rest.iter().all(|other| other == first) => {
                        return Ok((*first).clone());
                    }
                    _ => {
                        return Err(Unbound::Refused(EngineError::new(
                            AMBIGUOUS_COLUMN,
                            format!("GROUP BY \"{name}\" is ambiguous"),
                        )));
                    }
                }
            }
        }
        if let Some(number) = position(item) {
            let index: usize = output_position(number, targets.len(), "GROUP BY")?;
            return Ok(targets[index].clone());
        }
        self.bind_expression(item)
    }

    /// The rows of a grouped `SELECT` reading `flat`, with `grouping`, and computing `columns`, its output columns and those its `ORDER BY` and `DISTINCT ON` add, all over references to the columns in scope. Each column read outside an aggregate and a grouping expression, also in an `AND` or `OR` list a folded part settled, is refused with 42803, as PostgreSQL's `check_ungrouped_columns` refuses it, except a table's column, which PostgreSQL allows when the `GROUP BY` lists the table's primary key, so it falls back. A `HAVING` condition without an aggregate or a volatile call moves into `WHERE` when there is a `GROUP BY`, and is copied into it when there is none, as PostgreSQL's planner moves it. Where PostgreSQL's answer depends on the order its plan reads or groups the rows in, as for `string_agg` without `ORDER BY`, a float sum, or which of two equal keys that print differently a group keeps, the engine gives one answer PostgreSQL could give. When an aggregate's argument, `FILTER` or `ORDER BY` can fail on several rows, the engine raises the error of the first failing row it reads, one PostgreSQL raises for that row, though its plan may read another first. Under a row limit, a grouping with an aggregate that has `DISTINCT` or `ORDER BY`, which PostgreSQL cannot hash, so it groups sorted rows and stops at the limit, falls back when such an input or a transition can fail.
    pub(crate) fn grouped_select(
        &mut self,
        mut flat: Flat,
        grouping: Grouping,
        columns: &[Bound],
    ) -> Result<Grouped, Unbound> {
        let scope: Vec<ScopeColumn> = flat.scope.clone();
        let tables: Vec<bool> = table_columns(&flat);
        let regrouping: Regrouping = Regrouping {
            groups: &grouping.groups,
            found: RefCell::new(Vec::new()),
            scope: &scope,
            tables: &tables,
        };
        let regroup = |bound: &Bound| regrouping.regrouped(bound, false);
        let outputs: Vec<Bound> = columns.iter().map(regroup).collect::<Result<_, _>>()?;
        let checking: Regrouping = Regrouping {
            groups: &grouping.groups,
            found: RefCell::new(Vec::new()),
            scope: &scope,
            tables: &tables,
        };
        for dropped in std::mem::take(&mut self.dropped) {
            checking.regrouped(&dropped, false)?;
        }
        let having: Vec<Bound> = grouping.having.clone().map(conjuncts).unwrap_or_default();
        let mut kept: Vec<Bound> = Vec::new();
        let mut moved: Vec<Bound> = Vec::new();
        for condition in &having {
            let rewritten: Bound = regroup(condition)?;
            let correlated: bool = condition.descendants().iter().any(
                |each| matches!(&each.expr, Expr::Sublink(sublink) if !sublink.args.is_empty()),
            );
            let stays: bool = calls_aggregate(condition) || condition.volatile() || correlated;
            if !stays {
                moved.push(substituted(condition, &scope));
            }
            if stays || grouping.groups.is_empty() {
                kept.push(rewritten);
            }
        }
        let aggregates: Vec<Aggregate> = regrouping
            .found
            .into_inner()
            .into_iter()
            .map(|aggregate| {
                let flat_of = |bound: &Bound| substituted(bound, &scope);
                Aggregate {
                    args: aggregate.args.iter().map(flat_of).collect(),
                    filter: aggregate.filter.as_ref().map(flat_of),
                    order_exprs: aggregate.order_exprs.iter().map(flat_of).collect(),
                    ..aggregate
                }
            })
            .collect();
        let groups: Vec<Bound> = grouping
            .groups
            .iter()
            .map(|group| substituted(group, &scope))
            .collect();
        let mut fold_targets: Vec<Bound> = columns
            .iter()
            .map(|bound| substituted(bound, &scope))
            .collect();
        for (group, flat_group) in grouping.groups.iter().zip(&groups) {
            if !columns.contains(group) {
                fold_targets.push(flat_group.clone());
            }
        }
        let mut folds: QueryFolds = QueryFolds {
            targets: fold_targets,
            quals: [flat.folded.clone(), flat.quals.clone()].concat(),
            values: flat.values.clone(),
            ..QueryFolds::default()
        };
        if !having.is_empty() {
            folds.quals.push(
                having
                    .iter()
                    .map(|each| substituted(each, &scope))
                    .collect(),
            );
        }
        if !moved.is_empty() {
            flat.quals.push(moved);
        }
        let read_by_aggregates: Vec<&Bound> = aggregates
            .iter()
            .flat_map(|aggregate| {
                aggregate
                    .args
                    .iter()
                    .chain(&aggregate.filter)
                    .chain(&aggregate.order_exprs)
            })
            .collect();
        let presorted: bool = aggregates
            .iter()
            .any(|aggregate| !aggregate.order.is_empty());
        if presorted
            && !groups.is_empty()
            && (read_by_aggregates.iter().any(|each| fallible(each))
                || aggregates.iter().any(transition_can_fail))
        {
            self.cut_risk = true;
        }
        let reads: Vec<Bound> = groups
            .iter()
            .cloned()
            .chain(read_by_aggregates.into_iter().cloned())
            .collect();
        let presort: Vec<(Bound, SortKey)> = presorted_keys(&aggregates);
        let equated = |key: &Bound| {
            flat.quals
                .iter()
                .flatten()
                .filter_map(equivalence)
                .any(|sides| sides.contains(&key))
        };
        if presort.iter().any(|(key, _)| equated(key)) {
            return Err(Unbound::Unsupported);
        }
        let mut input: Plan = self.input_plan(flat, &reads, true)?;
        if !presort.is_empty() {
            input = sorted_input(input, &reads, presort);
        }
        let types: Vec<_> = groups.iter().map(|group| group.sql_type).collect();
        let comparisons: Vec<Comparison> = self.comparisons(&types)?;
        let mut plan: Plan = Plan::Aggregate(Box::new(input), groups, comparisons, aggregates);
        if !kept.is_empty() {
            plan = Plan::Filter(Box::new(plan), by_cost(kept));
        }
        let grouping_outputs: Vec<usize> = (0..columns.len())
            .filter(|index| grouping.groups.contains(&columns[*index]))
            .collect();
        Ok(Grouped {
            plan: Plan::Project(Box::new(plan), outputs),
            folds,
            grouping_outputs,
        })
    }
}

/// Whether each column of `flat`'s scope reads a table's column directly.
fn table_columns(flat: &Flat) -> Vec<bool> {
    let mut owners: Vec<bool> = Vec::new();
    for base in &flat.bases {
        let table: bool = matches!(base.source, Source::Table(_));
        owners.extend(std::iter::repeat_n(table, base.width));
    }
    flat.scope
        .iter()
        .map(|each| match each.expr.expr {
            Expr::Column(index) => owners.get(index).copied().unwrap_or(false),
            _ => false,
        })
        .collect()
}

/// What rewriting a grouped query's expressions to read its grouped row needs: its grouping expressions, the aggregates found so far, the columns in scope, and whether each reads a table's column directly.
struct Regrouping<'a> {
    groups: &'a [Bound],
    found: RefCell<Vec<Aggregate>>,
    scope: &'a [ScopeColumn],
    tables: &'a [bool],
}

impl Regrouping<'_> {
    /// `bound`, over references to the columns in scope, as the grouped row reads it: each part equal to a grouping expression its column, each aggregate the column after the grouping expressions it adds to those found, or finds there; a column read otherwise is refused with 42803 naming it, as a column a subquery reads from it when `from_subquery`, or falls back when a table holds it.
    fn regrouped(&self, bound: &Bound, from_subquery: bool) -> Result<Bound, Unbound> {
        if let Some(index) = self.groups.iter().position(|group| group == bound) {
            return Ok(column(index, bound.sql_type));
        }
        match &bound.expr {
            Expr::Aggregate(aggregate) => {
                let mut found = self.found.borrow_mut();
                let index: usize = match found.iter().position(|each| each == &**aggregate) {
                    Some(index) => index,
                    None => {
                        found.push((**aggregate).clone());
                        found.len() - 1
                    }
                };
                Ok(column(self.groups.len() + index, bound.sql_type))
            }
            Expr::Column(index) if self.tables[*index] => Err(Unbound::Unsupported),
            Expr::Column(index) => {
                let read: &ScopeColumn = &self.scope[*index];
                let relation: &str = read.relation.as_deref().unwrap_or("unnamed_subquery");
                Err(grouping_error(match from_subquery {
                    true => format!(
                        "subquery uses ungrouped column \"{relation}.{}\" from outer query",
                        read.name
                    ),
                    false => format!(
                        "column \"{relation}.{}\" must appear in the GROUP BY clause or be used in an aggregate function",
                        read.name
                    ),
                }))
            }
            _ => {
                let failure: RefCell<Option<Unbound>> = RefCell::new(None);
                let rewritten: Bound = bound.mapped(&|child| {
                    if failure.borrow().is_some() {
                        return child.clone();
                    }
                    let from_subquery: bool = from_subquery
                        || matches!(&bound.expr, Expr::Sublink(sublink) if sublink.args.contains(child));
                    match self.regrouped(child, from_subquery) {
                        Ok(rewritten) => rewritten,
                        Err(error) => {
                            *failure.borrow_mut() = Some(error);
                            child.clone()
                        }
                    }
                });
                match failure.into_inner() {
                    Some(error) => Err(error),
                    None => Ok(rewritten),
                }
            }
        }
    }
}
