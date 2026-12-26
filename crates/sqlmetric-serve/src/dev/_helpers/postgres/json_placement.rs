//! Where dev answers `json_build_object`, which it holds as text where PostgreSQL 17 answers `json`: no operator compares a `json`, no `ORDER BY`, `GROUP BY`, `DISTINCT` or set operation reads one, and no string function takes one, so a call is answered only where its value reaches the client as it is, over arguments whose JSON form dev writes as PostgreSQL does.

use std::num::NonZeroUsize;
use std::ops::ControlFlow;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::DFSchema;
use datafusion::common::tree_node::{TreeNode, TreeNodeRecursion};
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{Expr, ExprSchemable, LogicalPlan};
use datafusion::sql::sqlparser::ast::{
    DataType as SqlDataType, Expr as SqlExpr, GroupByExpr, Ident, OrderByKind, Query, SelectItem,
    SetExpr, Statement, Value, visit_expressions,
};

use crate::dev::constants::JSON_BUILD_OBJECT;

/// Whether `statement` calls `json_build_object` anywhere but where its value reaches the client as it is: as a column of the statement's own query, or a cursor's, written as the call, a `CASE` whose every result is such a value or NULL, a cast of one to `text`, or a scalar subquery whose column is one, in a query of one `SELECT`, without `DISTINCT`, whose `ORDER BY` and `GROUP BY` name no such column by its position or its name. A call anywhere else, its arguments included, is counted as misplaced.
pub(crate) fn misplaced_json(statement: &Statement) -> bool {
    let mut calls: usize = 0;
    let _ = visit_expressions(statement, |expression: &SqlExpr| {
        calls += usize::from(json_call(expression));
        ControlFlow::<()>::Continue(())
    });
    let placed: usize = match statement {
        Statement::Query(query) => placed_in_query(query),
        Statement::Declare { stmts } => stmts
            .iter()
            .filter_map(|declare| declare.for_query.as_deref())
            .map(placed_in_query)
            .sum(),
        _ => 0,
    };
    placed < calls
}

/// The type, as DataFusion names it, or the error resolving it, of the first argument of a `json_build_object` call anywhere in `plan`, its subqueries included, whose JSON form dev does not write as PostgreSQL 17 does: any but NULL, a boolean, an integer of 2, 4 or 8 bytes, or text. A float's depends on `extra_float_digits`, a computed `numeric`'s on its display scale, an `oid`'s, a `bytea`'s, an interval's and a zoned timestamp's differ, and an array or record is written as quoted text where PostgreSQL writes JSON.
pub(crate) fn unwritten_json_argument(plan: &LogicalPlan) -> Option<String> {
    let mut unwritten: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                if let Expr::ScalarFunction(ScalarFunction { func, args }) = inner
                    && func.name().eq_ignore_ascii_case(JSON_BUILD_OBJECT)
                    && unwritten.is_none()
                {
                    unwritten =
                        args.iter()
                            .find_map(|argument: &Expr| match argument.get_type(&schema) {
                                Ok(data_type) if written(&data_type) => None,
                                Ok(data_type) => Some(data_type.to_string()),
                                Err(error) => Some(error.to_string()),
                            });
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(TreeNodeRecursion::Continue)
    });
    unwritten
}

/// Whether dev writes a `json_build_object` argument of `data_type` as PostgreSQL 17 does.
fn written(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Null
            | DataType::Boolean
            | DataType::Int16
            | DataType::Int32
            | DataType::Int64
            | DataType::Utf8
            | DataType::LargeUtf8
            | DataType::Utf8View
    )
}

/// Whether `expression` calls `json_build_object`, by its last name.
fn json_call(expression: &SqlExpr) -> bool {
    matches!(
        expression,
        SqlExpr::Function(function) if function
            .name
            .0
            .last()
            .and_then(|part| part.as_ident())
            .is_some_and(|ident| ident.value.eq_ignore_ascii_case(JSON_BUILD_OBJECT))
    )
}

/// How many `json_build_object` calls `query`'s columns answer as they are: none for a query of a set operation or `DISTINCT`, nor for a column its `ORDER BY` or `GROUP BY` names by its position, by its alias, or, for a column without one, by any bare name, which may be the name PostgreSQL gives it.
fn placed_in_query(query: &Query) -> usize {
    let SetExpr::Select(select) = query.body.as_ref() else {
        return 0;
    };
    if select.distinct.is_some() {
        return 0;
    }
    let mut named: Vec<&SqlExpr> = match &select.group_by {
        GroupByExpr::Expressions(expressions, _) => expressions.iter().collect(),
        GroupByExpr::All(_) => return 0,
    };
    if let Some(order_by) = &query.order_by {
        match &order_by.kind {
            OrderByKind::Expressions(ordered) => {
                named.extend(ordered.iter().map(|order| &order.expr));
            }
            OrderByKind::All(_) => return 0,
        }
    }
    select
        .projection
        .iter()
        .enumerate()
        .map(|(index, item)| placed_in_column(item, index + 1, &named))
        .sum()
}

/// How many `json_build_object` calls `item`, the column at `position`, counted from 1, answers as they are: none when one of `named`, the query's `ORDER BY` and `GROUP BY` items, may name it, as `names_column` reads them.
fn placed_in_column(item: &SelectItem, position: usize, named: &[&SqlExpr]) -> usize {
    let (expression, alias) = match item {
        SelectItem::UnnamedExpr(expression) => (expression, None),
        SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias)),
        _ => return 0,
    };
    match named.iter().any(|name| names_column(name, position, alias)) {
        true => 0,
        false => placed_in_expression(expression),
    }
}

/// How many `json_build_object` calls `expression`, a column, answers as they are: the call itself, its arguments' calls aside; a parenthesized or `text`-cast such value; a `CASE` whose every result is one or NULL, as `json_or_null` reads it; or a scalar subquery whose column is one.
fn placed_in_expression(expression: &SqlExpr) -> usize {
    match expression {
        _ if json_call(expression) => 1,
        SqlExpr::Nested(inner) => placed_in_expression(inner),
        SqlExpr::Cast {
            expr,
            data_type: SqlDataType::Text,
            ..
        } => placed_in_expression(expr),
        SqlExpr::Case {
            conditions,
            else_result,
            ..
        } => conditions
            .iter()
            .map(|when| &when.result)
            .chain(else_result.as_deref())
            .map(json_or_null)
            .sum::<Option<usize>>()
            .unwrap_or_default(),
        SqlExpr::Subquery(query) => placed_in_query(query),
        _ => 0,
    }
}

/// How many `json_build_object` calls `result`, one result of a `CASE`, answers as they are: none for NULL, which PostgreSQL reads as a `json` NULL, and none, as no `json` result, for any other value, which PostgreSQL reads as `json` input.
fn json_or_null(result: &SqlExpr) -> Option<usize> {
    match result {
        SqlExpr::Value(value) if matches!(value.value, Value::Null) => Some(usize::MIN),
        _ => NonZeroUsize::new(placed_in_expression(result)).map(usize::from),
    }
}

/// Whether `name`, an `ORDER BY` or `GROUP BY` item, may name the column at `position`, counted from 1, of alias `alias`: by its position, or by a bare name that is its alias or, for a column without one, may be the name PostgreSQL gives it.
fn names_column(name: &SqlExpr, position: usize, alias: Option<&Ident>) -> bool {
    match name {
        SqlExpr::Value(value) => matches!(
            &value.value,
            Value::Number(number, _) if number.parse::<usize>().ok() == Some(position)
        ),
        SqlExpr::Identifier(ident) => {
            alias.is_none_or(|alias| alias.value.eq_ignore_ascii_case(&ident.value))
        }
        _ => false,
    }
}
