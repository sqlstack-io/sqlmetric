//! Where dev answers `json_build_object`, which it holds as text where PostgreSQL 17 answers `json`: no operator compares a `json`, no `ORDER BY`, `GROUP BY`, `DISTINCT` or set operation reads one, and no string function takes one, so a call is answered only where its value reaches the client as it is, over arguments whose JSON form dev writes as PostgreSQL does.

use std::num::NonZeroUsize;
use std::ops::ControlFlow;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::DFSchema;
use datafusion::common::tree_node::{TreeNode, TreeNodeRecursion};
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{Cast, Distinct, Expr, ExprSchemable, LogicalPlan, TryCast};
use datafusion::sql::sqlparser::ast::{
    CaseWhen, DataType as SqlDataType, Expr as SqlExpr, GroupByExpr, Ident, OrderByKind, Query,
    SelectItem, SetExpr, Statement, Value, visit_expressions,
};

use crate::dev::constants::{INTEGER_TEXT, JSON_BUILD_OBJECT};

/// Whether `statement` calls `json_build_object` anywhere but where its value reaches the client as it is: as a column of the statement's own query, or a cursor's, written as the call, a `CASE` whose every result is such a value or NULL, a cast of one to `text`, or a scalar subquery whose column is one, in a query of one `SELECT`, without `DISTINCT`, whose `ORDER BY`, `GROUP BY` and `HAVING` name no such column but one cast to `text`, as `Form` and `names_column` read them. A call anywhere else, its arguments included, is counted as misplaced.
pub(crate) fn misplaced_json(statement: &Statement) -> bool {
    let mut calls: usize = 0;
    let _ = visit_expressions(statement, |expression: &SqlExpr| {
        calls += usize::from(json_call(expression));
        ControlFlow::<()>::Continue(())
    });
    let placed: usize = match statement {
        Statement::Query(query) => placed_in_query(query, Form::Sent),
        Statement::Declare { stmts } => stmts
            .iter()
            .filter_map(|declare| declare.for_query.as_deref())
            .map(|query| placed_in_query(query, Form::Sent))
            .sum(),
        _ => 0,
    };
    placed < calls
}

/// The type, as DataFusion names it, or the error resolving it, of the first argument of a `json_build_object` call anywhere in `plan`, its subqueries included, whose JSON form dev does not write as PostgreSQL 17 does: any but NULL, a boolean, an integer of 2 or 8 bytes, or text. Dev holds an `oid` or reg type as a 4-byte integer, which PostgreSQL writes as a string or a name, so a 4-byte integer is refused too; a float's depends on `extra_float_digits`, a computed `numeric`'s on its display scale, a `bytea`'s, an interval's and a zoned timestamp's differ, and an array or record is written as quoted text where PostgreSQL writes JSON. A plan calling it that casts a 4-byte integer to text in any column it computes, as `integer_text_column` finds, is named by `INTEGER_TEXT`, since that text may reach an argument through a column or subquery.
pub(crate) fn unwritten_json_argument(plan: &LogicalPlan) -> Option<String> {
    let mut called: bool = false;
    let mut unwritten: Option<String> = None;
    let _ = plan.apply_with_subqueries(|node: &LogicalPlan| {
        let schema: DFSchema = merge_schema(&node.inputs());
        let _ = node.apply_expressions(|expression: &Expr| {
            expression.apply(|inner: &Expr| {
                if let Expr::ScalarFunction(ScalarFunction { func, args }) = inner
                    && func.name().eq_ignore_ascii_case(JSON_BUILD_OBJECT)
                {
                    called = true;
                    unwritten = unwritten.take().or_else(|| {
                        args.iter()
                            .find_map(|argument: &Expr| unwritten_argument(argument, &schema))
                    });
                }
                Ok(TreeNodeRecursion::Continue)
            })
        });
        Ok(TreeNodeRecursion::Continue)
    });
    match unwritten {
        None if called && integer_text_column(plan) => Some(INTEGER_TEXT.to_owned()),
        other => other,
    }
}

/// What names `argument`, read over `schema`, when dev does not write it in `json_build_object` as PostgreSQL 17 does: `INTEGER_TEXT` when it casts a 4-byte integer to text, as `integer_text` finds; its type, as DataFusion names it, unless `written`; or the error resolving it.
fn unwritten_argument(argument: &Expr, schema: &DFSchema) -> Option<String> {
    match argument.get_type(schema) {
        Ok(_) if integer_text(argument, schema) => Some(INTEGER_TEXT.to_owned()),
        Ok(data_type) if written(&data_type) => None,
        Ok(data_type) => Some(data_type.to_string()),
        Err(error) => Some(error.to_string()),
    }
}

/// Whether a projection, aggregate, window, `DISTINCT ON` or `VALUES` anywhere in `plan`, its subqueries included, casts a 4-byte integer to text, as `integer_text` finds: a column computed so may reach a `json_build_object` argument. A filter's or join's condition computes no column, so reflection comparing a reg type's text there still answers.
fn integer_text_column(plan: &LogicalPlan) -> bool {
    let mut found: bool = false;
    let walked = plan.apply_with_subqueries(|node: &LogicalPlan| {
        if matches!(
            node,
            LogicalPlan::Projection(_)
                | LogicalPlan::Aggregate(_)
                | LogicalPlan::Window(_)
                | LogicalPlan::Values(_)
                | LogicalPlan::Distinct(Distinct::On(_))
        ) {
            let schema: DFSchema = merge_schema(&node.inputs());
            node.apply_expressions(|expression: &Expr| {
                found = integer_text(expression, &schema);
                Ok(stop_when(found))
            })?;
        }
        Ok(stop_when(found))
    });
    found || walked.is_err()
}

/// `Stop` once `found`, else `Continue`.
fn stop_when(found: bool) -> TreeNodeRecursion {
    if found {
        TreeNodeRecursion::Stop
    } else {
        TreeNodeRecursion::Continue
    }
}

/// Whether `argument`, read over `schema`, casts a 4-byte integer to text anywhere in it: dev holds an `oid` or reg type as one, and writes its number where PostgreSQL writes a reg type's name.
fn integer_text(argument: &Expr, schema: &DFSchema) -> bool {
    argument
        .exists(|inner: &Expr| {
            Ok(match inner {
                Expr::Cast(Cast { expr, field }) | Expr::TryCast(TryCast { expr, field }) => {
                    matches!(
                        field.data_type(),
                        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
                    ) && matches!(expr.get_type(schema), Ok(DataType::Int32))
                }
                _ => false,
            })
        })
        .unwrap_or(true)
}

/// Whether dev writes a `json_build_object` argument of `data_type` as PostgreSQL 17 does.
fn written(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Null
            | DataType::Boolean
            | DataType::Int16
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

/// What a column or scalar subquery answers from `json_build_object`: its `json`, which PostgreSQL neither compares, sorts nor groups, and which a `CASE` matches only with `json`; that `json` cast to `text`, which PostgreSQL reads as text; or either, as a column of the statement's own query sends it.
#[derive(Clone, Copy)]
enum Form {
    Json,
    Text,
    Sent,
}

/// How many `json_build_object` calls `query`'s columns answer as they are, each in `form`: none for a query of a set operation or `DISTINCT`, nor in `json` for a column its `ORDER BY`, `GROUP BY` or `HAVING` may name, as `names_column` reads them.
fn placed_in_query(query: &Query, form: Form) -> usize {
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
    named.extend(select.having.as_ref());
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
        .map(|(index, item)| placed_in_column(item, index + 1, &named, form))
        .sum()
}

/// How many `json_build_object` calls `item`, the column at `position`, counted from 1, answers as they are in `form`: in `text` only when one of `named`, the query's `ORDER BY`, `GROUP BY` and `HAVING` items, may name it.
fn placed_in_column(item: &SelectItem, position: usize, named: &[&SqlExpr], form: Form) -> usize {
    let (expression, alias) = match item {
        SelectItem::UnnamedExpr(expression) => (expression, None),
        SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias)),
        _ => return 0,
    };
    let compared: bool = named.iter().any(|name| names_column(name, position, alias));
    match (compared, form) {
        (true, Form::Json) => 0,
        (true, _) | (false, Form::Text) => text_valued(expression),
        (false, Form::Json) => json_valued(expression),
        (false, Form::Sent) => json_valued(expression) + text_valued(expression),
    }
}

/// How many `json_build_object` calls `expression` answers as `json`: the call itself, its arguments' calls aside; a parenthesized such value; a `CASE` whose every result is one or NULL, as `matched_results` reads it; or a scalar subquery whose column is one.
fn json_valued(expression: &SqlExpr) -> usize {
    match expression {
        _ if json_call(expression) => 1,
        SqlExpr::Nested(inner) => json_valued(inner),
        SqlExpr::Case {
            conditions,
            else_result,
            ..
        } => matched_results(conditions, else_result.as_deref(), json_valued),
        SqlExpr::Subquery(query) => placed_in_query(query, Form::Json),
        _ => 0,
    }
}

/// How many `json_build_object` calls `expression` answers as `text`: a `json` value, as `json_valued` counts it, or a `text` one, cast to `text`; a parenthesized such value; a `CASE` whose every result is one or NULL, as `matched_results` reads it; or a scalar subquery whose column is one.
fn text_valued(expression: &SqlExpr) -> usize {
    match expression {
        SqlExpr::Cast {
            expr,
            data_type: SqlDataType::Text,
            ..
        } => json_valued(expr) + text_valued(expr),
        SqlExpr::Nested(inner) => text_valued(inner),
        SqlExpr::Case {
            conditions,
            else_result,
            ..
        } => matched_results(conditions, else_result.as_deref(), text_valued),
        SqlExpr::Subquery(query) => placed_in_query(query, Form::Text),
        _ => 0,
    }
}

/// How many `json_build_object` calls a `CASE` of `conditions` and `else_result` answers, each counted by `valued`: none unless every result is NULL or a value `valued` counts, since PostgreSQL matches its results' types, reading another value, such as a text literal, as `json` input, and refusing `json` beside `text`.
fn matched_results(
    conditions: &[CaseWhen],
    else_result: Option<&SqlExpr>,
    valued: fn(&SqlExpr) -> usize,
) -> usize {
    conditions
        .iter()
        .map(|when| &when.result)
        .chain(else_result)
        .map(|result| match result {
            SqlExpr::Value(value) if matches!(value.value, Value::Null) => Some(usize::MIN),
            _ => NonZeroUsize::new(valued(result)).map(usize::from),
        })
        .sum::<Option<usize>>()
        .unwrap_or_default()
}

/// Whether `name`, an `ORDER BY`, `GROUP BY` or `HAVING` item, may name the column at `position`, counted from 1, of alias `alias`: by its position anywhere in it, as a grouping set or a parenthesized position names it, or by a bare name anywhere in it that is its alias or, for a column without one, may be the name PostgreSQL gives it, since DataFusion reads an alias inside an expression too.
fn names_column(name: &SqlExpr, position: usize, alias: Option<&Ident>) -> bool {
    visit_expressions(name, |inner: &SqlExpr| match inner {
        SqlExpr::Value(value)
            if matches!(
                &value.value,
                Value::Number(number, _) if number.parse::<usize>().ok() == Some(position)
            ) =>
        {
            ControlFlow::Break(())
        }
        SqlExpr::Identifier(ident)
            if alias.is_none_or(|alias| alias.value.eq_ignore_ascii_case(&ident.value)) =>
        {
            ControlFlow::Break(())
        }
        _ => ControlFlow::Continue(()),
    })
    .is_break()
}
