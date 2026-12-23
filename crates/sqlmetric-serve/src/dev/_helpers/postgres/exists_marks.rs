//! `ExistsMarks`: answers each correlated `EXISTS` a query selects, as Excel's and Google Sheets' catalog reads do inside a `CASE`, which DataFusion plans only in a filter.

use std::sync::Arc;

use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, JoinType, Result};
use datafusion::logical_expr::expr::Exists;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::{conjunction, split_conjunction};
use datafusion::logical_expr::{
    Expr, Filter, LogicalPlan, LogicalPlanBuilder, Projection, Subquery,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::constants::EXISTS_MARK;

/// Plans each `EXISTS` a projection selects whose subquery filters on the outer row, as a mark join of the projection's input with the subquery's rows on the conditions that read the outer row: each input row is kept once, marked true when some subquery row meets them, as PostgreSQL's `EXISTS` answers, false otherwise, and `NOT EXISTS` reads the mark negated. A subquery of another shape, or one that reads a query further out, is left as written for DataFusion to refuse. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct ExistsMarks;

impl AnalyzerRule for ExistsMarks {
    fn name(&self) -> &str {
        "sqlmetric_exists_marks"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| match plan {
            LogicalPlan::Projection(projection) => marked(projection),
            other => Ok(Transformed::no(other)),
        })
        .data()
    }
}

/// `projection` with each correlated `EXISTS` it selects read from a mark its input now carries.
fn marked(projection: Projection) -> Result<Transformed<LogicalPlan>> {
    let mut selects_exists: bool = false;
    for expression in &projection.expr {
        selects_exists |= expression.exists(|expression: &Expr| {
            Ok(matches!(expression, Expr::Exists(exists) if !exists.subquery.outer_ref_columns.is_empty()))
        })?;
    }
    if !selects_exists {
        return Ok(Transformed::no(LogicalPlan::Projection(projection)));
    }
    let names: NamePreserver = NamePreserver::new_for_projection();
    let mut input: LogicalPlan = Arc::unwrap_or_clone(projection.input);
    let mut expressions: Vec<Expr> = Vec::with_capacity(projection.expr.len());
    for expression in projection.expr {
        let name = names.save(&expression);
        let rewritten: Transformed<Expr> = expression.transform_up(|expression: Expr| {
            let Expr::Exists(Exists { subquery, negated }) = expression else {
                return Ok(Transformed::no(expression));
            };
            match mark_join(&input, &subquery)? {
                Some((joined, mark)) => {
                    input = joined;
                    Ok(Transformed::yes(if negated { !mark } else { mark }))
                }
                None => Ok(Transformed::no(Expr::Exists(Exists { subquery, negated }))),
            }
        })?;
        expressions.push(name.restore(rewritten.data));
    }
    Ok(Transformed::yes(LogicalPlan::Projection(
        Projection::try_new(expressions, Arc::new(input))?,
    )))
}

/// `input` mark-joined with `subquery`'s rows, with the column holding the mark, when `subquery` filters its rows on conditions that read only `input`'s columns from outside it, past any select list, which `EXISTS` does not read; `None` otherwise, and when a condition or the rows read a subquery, whose outer columns the join could not bind, or the rows name a relation `input` also names, which the join's conditions could not tell apart.
fn mark_join(input: &LogicalPlan, subquery: &Subquery) -> Result<Option<(LogicalPlan, Expr)>> {
    for outer in &subquery.outer_ref_columns {
        let Expr::OuterReferenceColumn(_, column) = outer else {
            return Ok(None);
        };
        if !input.schema().has_column(column) {
            return Ok(None);
        }
    }
    let mut rows: &LogicalPlan = subquery.subquery.as_ref();
    while let LogicalPlan::Projection(projection) = rows {
        rows = projection.input.as_ref();
    }
    let LogicalPlan::Filter(filter) = rows else {
        return Ok(None);
    };
    let mut on: Vec<Expr> = Vec::new();
    let mut own: Vec<Expr> = Vec::new();
    for condition in split_conjunction(&filter.predicate) {
        if condition.contains_outer() {
            on.push(
                condition
                    .clone()
                    .transform(|expression: Expr| match expression {
                        Expr::OuterReferenceColumn(_, column) => {
                            Ok(Transformed::yes(Expr::Column(column)))
                        }
                        other => Ok(Transformed::no(other)),
                    })
                    .data()?,
            );
        } else {
            own.push(condition.clone());
        }
    }
    let right: LogicalPlan = match conjunction(own) {
        Some(predicate) => {
            LogicalPlan::Filter(Filter::try_new(predicate, Arc::clone(&filter.input))?)
        }
        None => filter.input.as_ref().clone(),
    };
    if on.is_empty()
        || !right.all_out_ref_exprs().is_empty()
        || reads_subquery(&on, &right)?
        || shares_relation(input, &right)
    {
        return Ok(None);
    }
    let joined: LogicalPlan = LogicalPlanBuilder::from(input.clone())
        .join_on(right, JoinType::LeftMark, on)?
        .build()?;
    let (qualifier, field) = joined
        .schema()
        .qualified_field(joined.schema().fields().len() - 1);
    let mark: Column = Column::new(qualifier.cloned(), field.name());
    let mut taken: usize = 0;
    for column in input.schema().columns() {
        taken += usize::from(column.name.starts_with(EXISTS_MARK));
    }
    let name: String = format!("{EXISTS_MARK}{taken}");
    let mut columns: Vec<Expr> = Vec::new();
    for column in input.schema().columns() {
        columns.push(Expr::Column(column));
    }
    columns.push(Expr::Column(mark).alias(&name));
    let marked: LogicalPlan = LogicalPlanBuilder::from(joined).project(columns)?.build()?;
    Ok(Some((marked, Expr::Column(Column::new_unqualified(name)))))
}

/// Whether any of `conditions`, or any expression of `rows`, reads a subquery.
fn reads_subquery(conditions: &[Expr], rows: &LogicalPlan) -> Result<bool> {
    let subquery = |expression: &Expr| {
        Ok(matches!(
            expression,
            Expr::ScalarSubquery(_) | Expr::Exists(_) | Expr::InSubquery(_)
        ))
    };
    for condition in conditions {
        if condition.exists(subquery)? {
            return Ok(true);
        }
    }
    rows.exists(|node: &LogicalPlan| {
        for expression in node.expressions() {
            if expression.exists(subquery)? {
                return Ok(true);
            }
        }
        Ok(false)
    })
}

/// Whether `rows` holds a column of a relation `input` holds too, by the same qualified name.
fn shares_relation(input: &LogicalPlan, rows: &LogicalPlan) -> bool {
    for (qualifier, field) in rows.schema().iter() {
        if qualifier.is_some()
            && input
                .schema()
                .has_column(&Column::new(qualifier.cloned(), field.name()))
        {
            return true;
        }
    }
    false
}
