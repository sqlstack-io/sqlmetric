//! `SetReturningRows`: returns a set-returning function's answer in a `SELECT` list as rows, as PostgreSQL does, where DataFusion answers one list, so `SELECT generate_series(1, 3)` answers three rows.

use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode, TreeNodeRecursion};
use datafusion::common::{
    Column, DFSchema, NullHandling, Result, ScalarValue, UnnestOptions, plan_err,
};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{
    Expr, ExprSchemable, LogicalPlan, LogicalPlanBuilder, Projection, Unnest, cast,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::constants::{
    GENERATE_SERIES, GROUPED_SET_RETURNING, SET_RETURNING_COLUMN, SET_RETURNING_FUNCTIONS,
    VECTOR_POSITIONS,
};

/// Turns each call of `SET_RETURNING_FUNCTIONS` in a projection into rows: the call's list is computed beneath the projection and unnested, and the projection reads its rows. When the `SELECT` also unnests, as in `SELECT unnest(indkey), generate_subscripts(indkey, 1)`, DataFusion has computed the calls beneath its unnest, which then unnests them too, so their rows pair up as PostgreSQL pairs them. It runs before type coercion, which would refuse a list where a row's value belongs; a second run, as a prepared statement's, finds each call already unnested and changes nothing.
#[derive(Debug)]
pub(crate) struct SetReturningRows;

impl AnalyzerRule for SetReturningRows {
    fn name(&self) -> &str {
        "sqlmetric_set_returning_rows"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        let rewritten: Transformed<LogicalPlan> = with_rows(plan)?;
        if !rewritten.transformed {
            return Ok(rewritten.data);
        }
        rewritten
            .data
            .transform_up_with_subqueries(|plan: LogicalPlan| {
                Ok(Transformed::yes(plan.recompute_schema()?))
            })
            .data()
    }
}

/// `plan` with the rows of each set-returning call in its projections, refusing one it groups or aggregates, which it cannot answer as rows. A projection beneath an unnest, which the `SELECT` list's `unnest` calls and this rule's own rewrite plan, has its calls unnested by that unnest, so their rows pair up with its own.
fn with_rows(plan: LogicalPlan) -> Result<Transformed<LogicalPlan>> {
    plan.transform_down_with_subqueries(|plan: LogicalPlan| match plan {
        LogicalPlan::Unnest(unnest)
            if matches!(unnest.input.as_ref(), LogicalPlan::Projection(_)) =>
        {
            unnesting_calls(unnest)
        }
        LogicalPlan::Projection(projection) if projection.expr.iter().any(calls_set_returning) => {
            Ok(Transformed::yes(rows(projection)?))
        }
        LogicalPlan::Aggregate(aggregate)
            if aggregate
                .group_expr
                .iter()
                .chain(&aggregate.aggr_expr)
                .any(calls_set_returning) =>
        {
            plan_err!("{GROUPED_SET_RETURNING}")
        }
        other => Ok(Transformed::no(other)),
    })
}

/// `projection` reading the rows of each set-returning call in it, under the names it had: the calls' lists are computed beneath it and unnested.
fn rows(projection: Projection) -> Result<LogicalPlan> {
    let Projection { expr, input, .. } = projection;
    let input: LogicalPlan = Arc::unwrap_or_clone(input);
    let (outer, calls): (Vec<Expr>, Vec<Expr>) = reading_rows(expr, input.schema(), 0)?;
    let columns: Vec<Column> = called_columns(&calls);
    let passed: Vec<Expr> = input
        .schema()
        .columns()
        .into_iter()
        .map(Expr::Column)
        .chain(calls)
        .collect();
    let unnested: LogicalPlan = LogicalPlanBuilder::from(input)
        .project(passed)?
        .unnest_columns_with_options(
            columns,
            UnnestOptions::new().with_null_handling(NullHandling::Drop),
        )?
        .build()?;
    Ok(LogicalPlan::Projection(Projection::try_new(
        outer,
        Arc::new(unnested),
    )?))
}

/// `unnest` also unnesting the set-returning calls of the projection beneath it, which DataFusion computes there for a `SELECT` list that also calls `unnest`, so their rows pair up with its own: each call joins the unnest, and the expression around it, such as a cast, is computed above it under the name the projection gave it. A call this rule already unnested is left as it is.
fn unnesting_calls(unnest: Unnest) -> Result<Transformed<LogicalPlan>> {
    let LogicalPlan::Projection(beneath) = Arc::unwrap_or_clone(Arc::clone(&unnest.input)) else {
        return Ok(Transformed::no(LogicalPlan::Unnest(unnest)));
    };
    let input: Transformed<LogicalPlan> = with_rows(Arc::unwrap_or_clone(beneath.input))?;
    let unnested: Vec<String> = unnest
        .exec_columns
        .iter()
        .map(|column: &Column| column.name().to_string())
        .collect();
    let (pending, mut kept): (Vec<Expr>, Vec<Expr>) =
        beneath.expr.into_iter().partition(|expression: &Expr| {
            calls_set_returning(expression)
                && !unnested.contains(&expression.schema_name().to_string())
        });
    if !input.transformed && pending.is_empty() {
        let projection: LogicalPlan =
            LogicalPlan::Projection(Projection::try_new(kept, Arc::new(input.data))?);
        return Ok(Transformed::new(
            LogicalPlan::Unnest(Unnest {
                input: Arc::new(projection),
                ..unnest
            }),
            false,
            TreeNodeRecursion::Jump,
        ));
    }
    let named: Vec<(Expr, String)> = pending
        .into_iter()
        .map(|expression: Expr| {
            let name: String = expression.schema_name().to_string();
            (unaliased(&expression).clone(), name)
        })
        .collect();
    let (above, calls): (Vec<Expr>, Vec<Expr>) = reading_rows(
        named
            .iter()
            .map(|(expression, _)| expression.clone())
            .collect(),
        input.data.schema(),
        unnest.exec_columns.len(),
    )?;
    let above: Vec<Expr> = above
        .into_iter()
        .zip(named)
        .map(|(expression, (_, name))| expression.alias(name))
        .collect();
    let kept_columns: Vec<Column> = kept.iter().flat_map(Expr::column_refs).cloned().collect();
    let produced: Vec<String> = kept
        .iter()
        .map(|expression: &Expr| expression.schema_name().to_string())
        .collect();
    for column in above.iter().flat_map(Expr::column_refs) {
        let missing: bool = !produced.contains(&column.flat_name())
            && !kept_columns.contains(column)
            && !column.name().starts_with(SET_RETURNING_COLUMN);
        if missing {
            kept.push(Expr::Column(column.clone()));
        }
    }
    let columns: Vec<Column> = called_columns(&calls);
    let projection: LogicalPlan = LogicalPlan::Projection(Projection::try_new(
        kept.into_iter().chain(calls).collect(),
        Arc::new(input.data),
    )?);
    let unnested: LogicalPlan = LogicalPlanBuilder::from(projection)
        .unnest_columns_with_options(
            unnest.exec_columns.into_iter().chain(columns).collect(),
            unnest.options,
        )?
        .build()?;
    let passed: Vec<Expr> = unnested
        .schema()
        .columns()
        .into_iter()
        .map(Expr::Column)
        .chain(above)
        .collect();
    Ok(Transformed::new(
        LogicalPlan::Projection(Projection::try_new(passed, Arc::new(unnested))?),
        true,
        TreeNodeRecursion::Jump,
    ))
}

/// `expressions`, over `schema`, with each set-returning call replaced by its rows, under the names they had, and the calls, each named as the column of its list, numbered from `first`. Rows of `generate_series` over `integer` arguments read as `integer`, as PostgreSQL's do.
fn reading_rows(
    expressions: Vec<Expr>,
    schema: &DFSchema,
    first: usize,
) -> Result<(Vec<Expr>, Vec<Expr>)> {
    let names: NamePreserver = NamePreserver::new_for_projection();
    let mut calls: Vec<Expr> = Vec::new();
    let mut read: Vec<Expr> = Vec::with_capacity(expressions.len());
    for expression in expressions {
        let name = names.save(&expression);
        let rewritten: Expr = expression
            .transform_down(|expression: Expr| {
                if !is_set_returning(&expression) {
                    return Ok(Transformed::no(expression));
                }
                let column: Column = set_returning_column(first + calls.len());
                let rows: Expr = if integer_rows(&expression, schema) {
                    cast(Expr::Column(column.clone()), DataType::Int32)
                } else {
                    Expr::Column(column.clone())
                };
                calls.push(expression.alias(column.name()));
                Ok(Transformed::new(rows, true, TreeNodeRecursion::Jump))
            })?
            .data;
        read.push(name.restore(rewritten));
    }
    Ok((read, calls))
}

/// The columns `calls`, each a call named as its column, are computed under.
fn called_columns(calls: &[Expr]) -> Vec<Column> {
    calls
        .iter()
        .map(|call: &Expr| Column::from_name(call.schema_name().to_string()))
        .collect()
}

/// Whether `expression` calls one of `SET_RETURNING_FUNCTIONS`.
fn calls_set_returning(expression: &Expr) -> bool {
    expression
        .exists(|expression: &Expr| Ok(is_set_returning(expression)))
        .unwrap_or(false)
}

/// Whether `expression` is a call of one of `SET_RETURNING_FUNCTIONS`.
fn is_set_returning(expression: &Expr) -> bool {
    matches!(expression, Expr::ScalarFunction(call) if SET_RETURNING_FUNCTIONS.contains(&call.func.name()))
}

/// `expression` without its alias.
fn unaliased(expression: &Expr) -> &Expr {
    match expression {
        Expr::Alias(alias) => unaliased(&alias.expr),
        other => other,
    }
}

/// Whether `call`, a set-returning call, returns PostgreSQL's `integer` where DataFusion's lists hold `bigint`: `generate_series` over arguments PostgreSQL types as `integer` or smaller, which an integer literal within `integer`'s range and an array's bounds are.
fn integer_rows(call: &Expr, schema: &DFSchema) -> bool {
    let Expr::ScalarFunction(call) = call else {
        return false;
    };
    call.func.name() == GENERATE_SERIES
        && call
            .args
            .iter()
            .all(|argument: &Expr| match unaliased(argument) {
                Expr::Literal(ScalarValue::Int64(Some(value)), _) => {
                    (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(value)
                }
                Expr::ScalarFunction(bound) if VECTOR_POSITIONS.contains(&bound.func.name()) => {
                    true
                }
                other => other.get_type(schema).is_ok_and(|data_type: DataType| {
                    matches!(
                        data_type,
                        DataType::Int8 | DataType::Int16 | DataType::Int32
                    )
                }),
            })
}

/// The column holding the list of the set-returning call at `position`.
fn set_returning_column(position: usize) -> Column {
    Column::from_name(format!("{SET_RETURNING_COLUMN}{position}"))
}
