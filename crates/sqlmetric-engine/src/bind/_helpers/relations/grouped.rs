//! A grouped `SELECT` bound as PostgreSQL 17 binds and plans it: `GROUP BY` items resolved, every column read outside an aggregate checked against them, `HAVING` conditions without aggregates moved into `WHERE`, and the plan that groups the rows, computes the aggregates once per group and filters the groups.

use std::cell::RefCell;

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::queries::models::Select;

use crate::bind::_helpers::relations::flatten::{by_cost, joins_rows};
use crate::bind::_helpers::relations::ordering::{output_position, position};
use crate::bind::_helpers::relations::queries::{column, conjuncts};
use crate::bind::_helpers::scalars::aggregate_calls::grouping_error;
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{
    Aggregate, AggregateContext, AggregateFunction, Binder, Bound, Comparison, Expr, Flat,
    Grouping, Plan, QueryFolds, ScopeColumn, Source, Unbound,
};
use crate::constants::AMBIGUOUS_COLUMN;
use crate::errors::EngineError;
use crate::values::models::PgType;

/// A grouped `SELECT`'s rows before its `DISTINCT`, sort and limits: the plan computing its output columns, the expressions PostgreSQL folds for it, how many grouping expressions it has, and which output columns are grouping expressions, which PostgreSQL never drops when an outer query reads none.
pub(crate) struct Grouped {
    pub(crate) plan: Plan,
    pub(crate) folds: QueryFolds,
    pub(crate) groups: usize,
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
fn substituted(bound: &Bound, scope: &[ScopeColumn]) -> Bound {
    match bound.expr {
        Expr::Column(index) => scope[index].expr.clone(),
        _ => bound.mapped(&|child| substituted(child, scope)),
    }
}

/// Whether two values of `pg_type` can be equal yet print differently, as `1.0` and `1.00`, `0` and `-0`, or `1 day` and `24 hours`, so which one a grouping or an aggregate keeps depends on the order PostgreSQL reads them in.
fn equal_but_distinct(pg_type: PgType) -> bool {
    matches!(
        pg_type,
        PgType::Numeric | PgType::Float4 | PgType::Float8 | PgType::Interval
    )
}

/// Whether `aggregate`'s result depends on the order it reads its rows in, other than through ties its sort leaves: a float sum, average or variance, which rounds as it adds, `string_agg`, and `min` or `max` of a type whose equal values can print differently.
fn order_sensitive(aggregate: &Aggregate) -> bool {
    let input: PgType = aggregate
        .args
        .first()
        .map_or(PgType::Int8, |arg| arg.sql_type.pg_type);
    match aggregate.function {
        AggregateFunction::Sum
        | AggregateFunction::Avg
        | AggregateFunction::VarSamp
        | AggregateFunction::VarPop
        | AggregateFunction::StddevSamp
        | AggregateFunction::StddevPop => matches!(input, PgType::Float4 | PgType::Float8),
        AggregateFunction::Min | AggregateFunction::Max => equal_but_distinct(input),
        AggregateFunction::StringAgg => true,
        _ => false,
    }
}

/// Whether PostgreSQL's answer for `aggregate` is the one the engine computes: one that does not depend on the order of its rows; one reading them in scan order, as when nothing groups, joins or sorts them; or one whose sort leaves only ties that are the same text, its `DISTINCT` or `ORDER BY` covering every argument that reads a column. `DISTINCT` over values that can be equal yet print differently keeps whichever PostgreSQL's sort puts first, so only `count` reads them.
fn answered_as_postgres(aggregate: &Aggregate, scan_order: bool) -> bool {
    let varying: Vec<usize> = (0..aggregate.args.len())
        .filter(|index| !aggregate.args[*index].columns().is_empty())
        .collect();
    let distinct_kept: bool = aggregate.function == AggregateFunction::Count
        || !varying
            .iter()
            .any(|index| equal_but_distinct(aggregate.args[*index].sql_type.pg_type));
    if aggregate.distinct && !distinct_kept {
        return false;
    }
    if !order_sensitive(aggregate) {
        return true;
    }
    let sorted: bool = aggregate.distinct || !aggregate.order.is_empty();
    if scan_order && !sorted {
        return true;
    }
    let covered: bool = varying.iter().all(|index| {
        aggregate.distinct
            || aggregate.order_exprs.contains(&aggregate.args[*index])
                && !equal_but_distinct(aggregate.args[*index].sql_type.pg_type)
    });
    sorted && covered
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
        self.aggregates = AggregateContext::Refused("GROUP BY");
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

    /// The rows of a grouped `SELECT` reading `flat`, with `grouping`, and computing `columns`, its output columns and those its `ORDER BY` and `DISTINCT ON` add, all over references to the columns in scope. Each column read outside an aggregate and a grouping expression is refused with 42803, as PostgreSQL's `check_ungrouped_columns` refuses it, except a table's column, which PostgreSQL allows when the `GROUP BY` lists the table's primary key, so it falls back. A `HAVING` condition without an aggregate or a volatile call moves into `WHERE` when there is a `GROUP BY`, and is copied into it when there is none, as PostgreSQL's planner moves it. The statement falls back where the order PostgreSQL reads or groups the rows in, which its costs choose, could change the answer or which error it raises.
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
        let regroup = |bound: &Bound| regrouping.regrouped(bound);
        let outputs: Vec<Bound> = columns.iter().map(regroup).collect::<Result<_, _>>()?;
        let having: Vec<Bound> = grouping.having.clone().map(conjuncts).unwrap_or_default();
        let mut kept: Vec<Bound> = Vec::new();
        let mut moved: Vec<Bound> = Vec::new();
        for condition in &having {
            let rewritten: Bound = regroup(condition)?;
            let stays: bool = calls_aggregate(condition) || condition.volatile();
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
        let scan_order: bool = grouping.groups.is_empty() && !joins_rows(&flat);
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
        let outputs_read: Vec<usize> = outputs
            .iter()
            .chain(&kept)
            .flat_map(Bound::columns)
            .collect();
        let representative_varies: bool = groups.iter().enumerate().any(|(index, group)| {
            equal_but_distinct(group.sql_type.pg_type) && outputs_read.contains(&index)
        });
        let after_grouping_fails: bool = outputs.iter().chain(&kept).any(fallible);
        if !aggregates
            .iter()
            .all(|aggregate| answered_as_postgres(aggregate, scan_order))
            || (!scan_order && read_by_aggregates.iter().any(|each| fallible(each)))
            || (!groups.is_empty() && (representative_varies || after_grouping_fails))
        {
            self.falls_back = true;
        }
        let reads: Vec<Bound> = groups
            .iter()
            .cloned()
            .chain(read_by_aggregates.into_iter().cloned())
            .collect();
        let input: Plan = self.input_plan(flat, &reads, true)?;
        let types: Vec<_> = groups.iter().map(|group| group.sql_type).collect();
        let comparisons: Vec<Comparison> = self.comparisons(&types)?;
        let count: usize = groups.len();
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
            groups: count,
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
    /// `bound`, over references to the columns in scope, as the grouped row reads it: each part equal to a grouping expression its column, each aggregate the column after the grouping expressions it adds to those found, or finds there; a column read otherwise is refused with 42803 naming it, or falls back when a table holds it.
    fn regrouped(&self, bound: &Bound) -> Result<Bound, Unbound> {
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
                Err(grouping_error(format!(
                    "column \"{relation}.{}\" must appear in the GROUP BY clause or be used in an aggregate function",
                    read.name
                )))
            }
            _ => {
                let failure: RefCell<Option<Unbound>> = RefCell::new(None);
                let rewritten: Bound = bound.mapped(&|child| {
                    if failure.borrow().is_some() {
                        return child.clone();
                    }
                    match self.regrouped(child) {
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
