//! `PlannableSubqueries`: plans the correlated scalar subqueries Postgres drivers send when they read the catalog, which DataFusion cannot decorrelate as written.

use std::collections::HashSet;
use std::sync::Arc;

use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DFSchemaRef, Result};
use datafusion::functions_aggregate::expr_fn::count;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::{conjunction, split_conjunction};
use datafusion::logical_expr::{
    AggregateUDF, BinaryExpr, Case, Expr, Filter, LogicalPlan, LogicalPlanBuilder, Operator,
    Projection, ScalarUDF, Subquery, lit,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::_helpers::postgres::single_value::{SingleRow, SingleValue};
use crate::dev::constants::{MOVED_SUBQUERY_ROWS, TOO_MANY_SUBQUERY_ROWS};

/// Rewrites each correlated scalar subquery DataFusion cannot decorrelate into one it can, with PostgreSQL's answer whenever the subquery returns at most one row, keeping each expression's name.
#[derive(Debug)]
pub(crate) struct PlannableSubqueries;

impl AnalyzerRule for PlannableSubqueries {
    fn name(&self) -> &str {
        "sqlmetric_plannable_subqueries"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let names: NamePreserver = NamePreserver::new(&plan);
            let outer: Vec<DFSchemaRef> = plan
                .inputs()
                .iter()
                .map(|input: &&LogicalPlan| Arc::clone(input.schema()))
                .collect();
            let enclosing = |column: &Column| {
                outer
                    .iter()
                    .any(|schema: &DFSchemaRef| schema.has_column(column))
            };
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| match expression {
                        Expr::ScalarSubquery(subquery)
                            if !subquery.outer_ref_columns.is_empty() =>
                        {
                            Ok(Transformed::yes(plannable(subquery, &enclosing, false)?))
                        }
                        other => Ok(Transformed::no(other)),
                    })?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `subquery` guarded by the conditions it reads only from the outer row, where `enclosing` holds each column they read: when a guard does not hold, the subquery returns no row and the guard answers NULL, as the subquery did. Its one column, when it reads outer columns, is computed outside it; otherwise, when DataFusion needs it, it is aggregated.
fn plannable(subquery: Subquery, enclosing: &dyn Fn(&Column) -> bool, moved: bool) -> Result<Expr> {
    let (plan, moved_here): (LogicalPlan, bool) =
        with_conditions_in_column(Arc::unwrap_or_clone(subquery.subquery))?;
    let moved: bool = moved || moved_here;
    let (plan, guards): (LogicalPlan, Vec<Expr>) = without_outer_conditions(plan, enclosing)?;
    let subquery: Subquery = Subquery {
        outer_ref_columns: plan.all_out_ref_exprs(),
        subquery: Arc::new(plan),
        ..subquery
    };
    let answer: Expr = match subquery.subquery.as_ref() {
        LogicalPlan::Projection(projection)
            if projection.expr.len() == 1
                && reads_outer(&projection.expr[0])
                && reads_only(&projection.expr[0], enclosing)
                && !matches!(rows_of(&projection.input), Rows::Grouped) =>
        {
            computed_outside(&subquery, projection, enclosing, moved)?
        }
        _ => {
            if needs_aggregate(&subquery) {
                ScalarUDF::new_from_impl(SingleRow::new(if moved {
                    MOVED_SUBQUERY_ROWS
                } else {
                    TOO_MANY_SUBQUERY_ROWS
                }))
                .call(vec![Expr::ScalarSubquery(aggregated(subquery)?)])
            } else {
                Expr::ScalarSubquery(subquery)
            }
        }
    };
    Ok(match conjunction(guards) {
        Some(guard) => Expr::Case(Case {
            expr: None,
            when_then_expr: vec![(Box::new(guard), Box::new(answer))],
            else_expr: None,
        }),
        None => answer,
    })
}

/// `plan`, a subquery's, with each condition of its filter that compares its own columns with the outer row's other than by equality, which DataFusion does not decorrelate, moved into its one column as `CASE WHEN condition THEN column END`, when it selects one column of a filter over no aggregate whose other conditions still compare it with the outer row by an equality, as a lookup by key does; without one, as for a range alone, or when a moved condition reads the key's own column again, as `n.oid = c.relnamespace AND n.oid <= c.relnamespace` does, which DataFusion cannot plan, nothing is moved and the statement guard refuses the subquery. Where the other conditions leave at most one row, as a scalar subquery needs, the column answers as the filter did: the row's column when the condition holds, NULL when it does not or is NULL, as for no row; where they leave more, dev cannot tell how many the condition keeps, so the subquery fails with `MOVED_SUBQUERY_ROWS` rather than PostgreSQL's message. It answers whether it moved one. An aggregate's subquery is left as it is, since moving a condition out of its filter would change what it aggregates.
fn with_conditions_in_column(plan: LogicalPlan) -> Result<(LogicalPlan, bool)> {
    let LogicalPlan::Projection(projection) = &plan else {
        return Ok((plan, false));
    };
    let [column] = projection.expr.as_slice() else {
        return Ok((plan, false));
    };
    let LogicalPlan::Filter(filter) = projection.input.as_ref() else {
        return Ok((plan, false));
    };
    if matches!(filter.input.as_ref(), LogicalPlan::Aggregate(_)) {
        return Ok((plan, false));
    }
    let (moved, kept): (Vec<&Expr>, Vec<&Expr>) = split_conjunction(&filter.predicate)
        .into_iter()
        .partition(|condition: &&Expr| compares_with_outer(condition));
    let keys: HashSet<&Column> = kept
        .iter()
        .filter(|condition: &&&Expr| is_outer_equality(condition))
        .flat_map(|condition: &&Expr| condition.column_refs())
        .collect();
    let rereads_key: bool = moved
        .iter()
        .flat_map(|condition: &&Expr| condition.column_refs())
        .any(|column: &Column| keys.contains(column));
    if keys.is_empty() || rereads_key {
        return Ok((plan, false));
    }
    let Some(condition) = conjunction(moved.into_iter().cloned()) else {
        return Ok((plan, false));
    };
    let (qualifier, field) = projection.schema.qualified_field(0);
    let answer: Expr = Expr::Case(Case {
        expr: None,
        when_then_expr: vec![(Box::new(condition), Box::new(column.clone().unalias()))],
        else_expr: None,
    })
    .alias_qualified(qualifier.cloned(), field.name());
    let input: LogicalPlan = match conjunction(kept.into_iter().cloned()) {
        Some(predicate) => {
            LogicalPlan::Filter(Filter::try_new(predicate, Arc::clone(&filter.input))?)
        }
        None => filter.input.as_ref().clone(),
    };
    Ok((
        LogicalPlan::Projection(Projection::try_new(vec![answer], Arc::new(input))?),
        true,
    ))
}

/// Whether `condition` compares a subquery's own columns with the outer row's other than as an equality of an expression of outer columns only with one of its own columns only, which DataFusion decorrelates.
pub(crate) fn compares_with_outer(condition: &Expr) -> bool {
    reads_outer(condition) && reads_own(condition) && !is_outer_equality(condition)
}

/// Whether `condition` equals an expression reading only outer columns to one reading none.
fn is_outer_equality(condition: &Expr) -> bool {
    let Expr::BinaryExpr(BinaryExpr {
        left,
        op: Operator::Eq,
        right,
    }) = condition
    else {
        return false;
    };
    let only_outer = |side: &Expr| reads_outer(side) && !reads_own(side);
    (only_outer(left) && !reads_outer(right)) || (only_outer(right) && !reads_outer(left))
}

/// Whether `expression` reads a column of the subquery's own.
fn reads_own(expression: &Expr) -> bool {
    expression
        .exists(|expression: &Expr| Ok(matches!(expression, Expr::Column(_))))
        .unwrap_or(true)
}

/// How many rows a subquery's input returns, as far as rewriting it outside matters.
enum Rows {
    /// An aggregate over no groups: exactly one row.
    One,
    /// An aggregate over groups, perhaps filtered by HAVING: DataFusion cannot count its rows per outer row.
    Grouped,
    /// Anything else: any number of rows, counted.
    Any,
}

/// How many rows `input` returns, under its projections and aliases.
fn rows_of(input: &LogicalPlan) -> Rows {
    match input {
        LogicalPlan::Projection(projection) => rows_of(&projection.input),
        LogicalPlan::SubqueryAlias(alias) => rows_of(&alias.input),
        LogicalPlan::Aggregate(aggregate) if aggregate.group_expr.is_empty() => Rows::One,
        LogicalPlan::Aggregate(_) => Rows::Grouped,
        LogicalPlan::Filter(filter)
            if matches!(filter.input.as_ref(), LogicalPlan::Aggregate(_)) =>
        {
            Rows::Grouped
        }
        _ => Rows::Any,
    }
}

/// The one column of `projection`, the plan of `subquery`, computed over the outer row, reading each column of the projection's input through a subquery of its own, and NULL when the input has no row. An aggregate over no groups always has one row, so it is not counted: DataFusion would count its rows per outer row and find none for an outer row without matches.
fn computed_outside(
    subquery: &Subquery,
    projection: &Projection,
    enclosing: &dyn Fn(&Column) -> bool,
    moved: bool,
) -> Result<Expr> {
    let input: &LogicalPlan = &projection.input;
    let over_input = |plan: LogicalPlan| -> Result<Expr> {
        plannable(
            Subquery {
                outer_ref_columns: plan.all_out_ref_exprs(),
                subquery: Arc::new(plan),
                ..subquery.clone()
            },
            enclosing,
            moved,
        )
    };
    let value: Expr = projection.expr[0]
        .clone()
        .unalias()
        .transform(|expression: Expr| match expression {
            Expr::OuterReferenceColumn(_, column) => Ok(Transformed::yes(Expr::Column(column))),
            Expr::Column(column) => {
                let read: LogicalPlan = LogicalPlanBuilder::from(input.clone())
                    .project(vec![Expr::Column(column)])?
                    .build()?;
                Ok(Transformed::yes(over_input(read)?))
            }
            other => Ok(Transformed::no(other)),
        })
        .data()?;
    if matches!(rows_of(input), Rows::One) {
        return Ok(value);
    }
    let rows: LogicalPlan = LogicalPlanBuilder::from(input.clone())
        .aggregate(Vec::<Expr>::new(), vec![count(lit(1)).alias("rows")])?
        .build()?;
    Ok(Expr::Case(Case {
        expr: None,
        when_then_expr: vec![(Box::new(over_input(rows)?.gt(lit(0i64))), Box::new(value))],
        else_expr: None,
    }))
}

/// `plan` without the conditions of its top filter, under its projections and aliases, that read only outer columns held by `enclosing`, and those conditions, reading the outer row's columns.
fn without_outer_conditions(
    plan: LogicalPlan,
    enclosing: &dyn Fn(&Column) -> bool,
) -> Result<(LogicalPlan, Vec<Expr>)> {
    match plan {
        LogicalPlan::Projection(_) | LogicalPlan::SubqueryAlias(_) => {
            let mut guards: Vec<Expr> = Vec::new();
            let plan: LogicalPlan = plan
                .map_children(|child: LogicalPlan| {
                    let (child, lifted): (LogicalPlan, Vec<Expr>) =
                        without_outer_conditions(child, enclosing)?;
                    guards.extend(lifted);
                    Ok(Transformed::yes(child))
                })
                .data()?;
            Ok((plan, guards))
        }
        LogicalPlan::Filter(filter) => {
            let (outer, inner): (Vec<&Expr>, Vec<&Expr>) = split_conjunction(&filter.predicate)
                .into_iter()
                .partition(|condition: &&Expr| {
                    reads_outer(condition)
                        && reads_only(condition, enclosing)
                        && !condition
                            .exists(|expression: &Expr| Ok(matches!(expression, Expr::Column(_))))
                            .unwrap_or(true)
                });
            if outer.is_empty() {
                return Ok((LogicalPlan::Filter(filter), Vec::new()));
            }
            let guards: Vec<Expr> = outer
                .into_iter()
                .map(|condition: &Expr| {
                    condition
                        .clone()
                        .transform(|expression: Expr| match expression {
                            Expr::OuterReferenceColumn(_, column) => {
                                Ok(Transformed::yes(Expr::Column(column)))
                            }
                            other => Ok(Transformed::no(other)),
                        })
                        .data()
                })
                .collect::<Result<Vec<Expr>>>()?;
            let plan: LogicalPlan = match conjunction(inner.into_iter().cloned()) {
                Some(predicate) => LogicalPlan::Filter(Filter::try_new(predicate, filter.input)?),
                None => Arc::unwrap_or_clone(filter.input),
            };
            Ok((plan, guards))
        }
        other => Ok((other, Vec::new())),
    }
}

/// Whether `expression` reads an outer column.
fn reads_outer(expression: &Expr) -> bool {
    expression
        .exists(|expression: &Expr| Ok(matches!(expression, Expr::OuterReferenceColumn(..))))
        .unwrap_or(false)
}

/// Whether every outer column `expression` reads is one `enclosing` holds, and it reads no subquery: in the projection's case it may read the subquery's own columns, which are read through subqueries of their own.
fn reads_only(expression: &Expr, enclosing: &dyn Fn(&Column) -> bool) -> bool {
    !expression
        .exists(|expression: &Expr| {
            Ok(match expression {
                Expr::OuterReferenceColumn(_, column) => !enclosing(column),
                Expr::ScalarSubquery(_) | Expr::Exists(_) | Expr::InSubquery(_) => true,
                _ => false,
            })
        })
        .unwrap_or(true)
}

/// Whether DataFusion would refuse `subquery` as a correlated scalar subquery that is not aggregated.
fn needs_aggregate(subquery: &Subquery) -> bool {
    let mut inner: &LogicalPlan = &subquery.subquery;
    loop {
        inner = match inner {
            LogicalPlan::Projection(projection) => &projection.input,
            LogicalPlan::SubqueryAlias(alias) => &alias.input,
            _ => break,
        };
    }
    let aggregated: bool = match inner {
        LogicalPlan::Aggregate(_) => true,
        LogicalPlan::Filter(filter) => matches!(filter.input.as_ref(), LogicalPlan::Aggregate(_)),
        _ => false,
    };
    !subquery.outer_ref_columns.is_empty()
        && !aggregated
        && subquery
            .subquery
            .max_rows()
            .is_none_or(|rows: usize| rows > 1)
        && subquery.subquery.schema().fields().len() == 1
}

/// `subquery` with its one column taken as `SingleValue` over no groups, keeping the column's name, for `SingleRow` to read on the outer row: PostgreSQL answers such a subquery only when it returns at most one row for the outer row, and fails it otherwise, as `SingleRow` does, with PostgreSQL's message, or with `MOVED_SUBQUERY_ROWS` when an outer condition was moved out of its filter.
fn aggregated(subquery: Subquery) -> Result<Subquery> {
    let (qualifier, field) = subquery.subquery.schema().qualified_field(0);
    let column: Expr = Expr::Column(Column::new(qualifier.cloned(), field.name()));
    let name: String = field.name().clone();
    let plan: LogicalPlan = LogicalPlanBuilder::from(Arc::unwrap_or_clone(subquery.subquery))
        .aggregate(
            Vec::<Expr>::new(),
            vec![
                AggregateUDF::new_from_impl(SingleValue::new())
                    .call(vec![column])
                    .alias(name),
            ],
        )?
        .build()?;
    Ok(Subquery {
        subquery: Arc::new(plan),
        ..subquery
    })
}
