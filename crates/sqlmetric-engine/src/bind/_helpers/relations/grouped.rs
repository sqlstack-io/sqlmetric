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
use crate::bind::main::presorted_keys::presorted_keys;
use crate::bind::models::{
    Aggregate, AggregateContext, Binder, Bound, Comparison, Expr, Flat, Grouping, Plan, QueryFolds,
    ScopeColumn, SortKey, Source, SublinkKind, Unbound,
};
use crate::constants::{AMBIGUOUS_COLUMN, GROUP_BY_CLAUSE};
use crate::errors::EngineError;
use crate::values::models::PgType;

/// A grouped `SELECT`'s rows before its `DISTINCT`, sort and limits: the plan computing its output columns, the expressions PostgreSQL folds for it, and which output columns are grouping expressions, which PostgreSQL never drops when an outer query reads none.
pub(crate) struct Grouped {
    pub(crate) plan: Plan,
    pub(crate) folds: QueryFolds,
    pub(crate) grouping_outputs: Vec<usize>,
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
pub(crate) fn substituted(bound: &Bound, scope: &[ScopeColumn]) -> Bound {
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
            if calls_aggregate(&bound) || self.settled_groups.iter().any(calls_aggregate) {
                self.aggregates = context;
                return Err(grouping_error(
                    "aggregate functions are not allowed in GROUP BY",
                ));
            }
            let bound: Bound = match bound.sql_type.pg_type {
                PgType::Unknown => self.cast_to(bound, plain(PgType::Text))?,
                _ => bound,
            };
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

    /// The rows of a grouped `SELECT` reading `flat`, with `grouping`, and computing `columns`, its output columns and those its `ORDER BY` and `DISTINCT ON` add, all over references to the columns in scope. Each column read outside an aggregate and a grouping expression, also in an `AND` or `OR` list a folded part settled, is refused with 42803, as PostgreSQL's `check_ungrouped_columns` refuses it, except a table's column, which PostgreSQL allows when the `GROUP BY` lists the table's primary key, so it is refused. A `HAVING` condition without an aggregate or a volatile call moves into `WHERE` when there is a `GROUP BY`, and is copied into it when there is none, as PostgreSQL's planner moves it. Where PostgreSQL's answer depends on the order its plan reads or groups the rows in, as for `string_agg` without `ORDER BY`, a float sum, or which of two equal keys that print differently a group keeps, the engine gives one answer PostgreSQL could give. When an aggregate's argument, `FILTER` or `ORDER BY` can fail on several rows, the engine raises the error of the first failing row it reads, one PostgreSQL raises for that row, though its plan may read another first. Under a row limit, a grouping with an aggregate that has `DISTINCT` or `ORDER BY`, which PostgreSQL cannot hash, so it groups sorted rows and stops at the limit, is refused when such an input or a transition can fail. A `HAVING` condition holding a subplan, a correlated subquery or an `IN`, which PostgreSQL hashes, stays in `HAVING`; one holding only an uncorrelated `EXISTS` or scalar subquery, an initplan computed once, moves to `WHERE` with the others calling no aggregate.
    pub(crate) fn grouped_select(
        &mut self,
        mut flat: Flat,
        grouping: Grouping,
        columns: &[Bound],
    ) -> Result<Grouped, Unbound> {
        let scope: Vec<ScopeColumn> = flat.scope.clone();
        let tables: Vec<bool> = table_columns(&flat);
        let sublinked: bool = grouping
            .groups
            .iter()
            .flat_map(Bound::descendants)
            .any(|each| matches!(each.expr, Expr::Sublink(_)));
        let regrouping: Regrouping = Regrouping {
            groups: &grouping.groups,
            found: RefCell::new(Vec::new()),
            scope: &scope,
            tables: &tables,
            sublinked,
        };
        let regroup = |bound: &Bound| regrouping.regrouped(bound, false);
        let outputs: Vec<Bound> = columns.iter().map(regroup).collect::<Result<_, _>>()?;
        let settled: Vec<Bound> = [
            grouping.groups.clone(),
            std::mem::take(&mut self.settled_groups),
        ]
        .concat();
        let checking: Regrouping = Regrouping {
            groups: &settled,
            found: RefCell::new(Vec::new()),
            scope: &scope,
            tables: &tables,
            sublinked,
        };
        for dropped in std::mem::take(&mut self.dropped) {
            checking.regrouped(&dropped, false)?;
        }
        let having: Vec<Bound> = grouping
            .having
            .clone()
            .map(|having| conjuncts(having, &self.session))
            .unwrap_or_default();
        let mut kept: Vec<Bound> = Vec::new();
        let mut moved: Vec<Bound> = Vec::new();
        for condition in &having {
            let rewritten: Bound = regroup(condition)?;
            let subplan: bool = condition.descendants().iter().any(|each| {
                matches!(&each.expr, Expr::Sublink(sublink)
                    if !sublink.args.is_empty() || sublink.kind == SublinkKind::Any)
            });
            let stays: bool = calls_aggregate(condition) || condition.volatile() || subplan;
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
        let input: Plan = self.input_plan(flat, &reads, true)?;
        let (input, groups): (Plan, Vec<Bound>) = self.set_expanded(input, groups)?;
        let types: Vec<_> = groups.iter().map(|group| group.sql_type).collect();
        let comparisons: Vec<Comparison> = self.comparisons(&types)?;
        let mut plan: Plan = Plan::Aggregate(Box::new(input), groups, comparisons, aggregates);
        if !kept.is_empty() {
            plan = Plan::Filter(Box::new(plan), by_cost(kept));
        }
        let (plan, outputs): (Plan, Vec<Bound>) = self.set_expanded(plan, outputs)?;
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

/// Whether each column of `flat`'s scope reads a `pg_catalog` table's column directly, a column PostgreSQL lets a query read ungrouped when it groups by the table's primary key, also through an outer join that holds the table or a `USING` or `NATURAL` join's merged column that reads it; an `information_schema` relation is a view or a table without one, whose ungrouped column PostgreSQL always refuses.
fn table_columns(flat: &Flat) -> Vec<bool> {
    let catalog: Vec<bool> = catalog_columns(flat);
    flat.scope
        .iter()
        .map(|each| match each.expr.expr {
            Expr::Column(index) => catalog.get(index).copied().unwrap_or(false),
            _ => false,
        })
        .collect()
}

/// Whether each column of `flat`'s relations, in their order, is a `pg_catalog` table's: a table's column that a scope entry reads as a `pg_catalog` relation's, or a column of an outer join, numbered by its sides' columns in scope, that reads such a column of a side.
fn catalog_columns(flat: &Flat) -> Vec<bool> {
    let mut read_as_catalog: Vec<bool> = Vec::new();
    for each in &flat.scope {
        if let (Expr::Column(index), Some(_)) = (&each.expr.expr, &each.row_type) {
            if read_as_catalog.len() <= *index {
                read_as_catalog.resize(*index + 1, false);
            }
            read_as_catalog[*index] = true;
        }
    }
    let mut columns: Vec<bool> = Vec::new();
    for base in &flat.bases {
        let start: usize = columns.len();
        match &base.source {
            Source::Table(_) => {
                for index in start..start + base.width {
                    columns.push(read_as_catalog.get(index).copied().unwrap_or(false));
                }
            }
            Source::OuterJoin(join) => {
                for side in [&join.left, &join.right] {
                    columns.extend(table_columns(side));
                }
            }
            _ => columns.extend(std::iter::repeat_n(false, base.width)),
        }
    }
    columns
}

/// What rewriting a grouped query's expressions to read its grouped row needs: its grouping expressions, the aggregates found so far, the columns in scope, whether each reads a table's column directly, and whether a grouping expression holds a subquery.
struct Regrouping<'a> {
    groups: &'a [Bound],
    found: RefCell<Vec<Aggregate>>,
    scope: &'a [ScopeColumn],
    tables: &'a [bool],
    sublinked: bool,
}

impl Regrouping<'_> {
    /// `bound`, over references to the columns in scope, as the grouped row reads it: each part equal to a grouping expression its column, each aggregate the column after the grouping expressions it adds to those found, or finds there; a column read otherwise is refused with 42803 naming it, as a column a subquery reads from it when `from_subquery`, or is refused when a table holds it or a grouping expression holds a subquery, which PostgreSQL matches by how it is written where the engine may not.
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
            Expr::Column(index) if self.tables[*index] || self.sublinked => {
                Err(Unbound::Unsupported)
            }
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
