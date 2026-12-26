//! `FloatWidening`: a `real` meeting an integer or a `numeric` in arithmetic, a comparison or `BETWEEN` is read as a `double precision`, as PostgreSQL 17 resolves `real` with `integer` to its `float48` and `float84` operators, where DataFusion casts the other side to `real`, so `1 / 3::real` answers a `double precision` and `16777217 = 16777216::real` is false; a `numeric` compared with a float is read as a `double precision` too, where DataFusion reads the float as `numeric(30, 15)`; an `IN` mixing them is split as PostgreSQL splits it; an `IN (subquery)` mixing them compares as a `double precision`; and a `numeric` cast to a float is cast through its text, rounding once as PostgreSQL does.

use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode, TreeNodeRecursion};
use datafusion::common::{Column, DFSchema, DataFusionError, Result};
use datafusion::logical_expr::expr::{Case, InList, InSubquery};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{
    Between, BinaryExpr, Cast, Expr, ExprSchemable, LogicalPlan, LogicalPlanBuilder, Operator,
    Subquery, Values,
};
use datafusion::optimizer::AnalyzerRule;
use datafusion::optimizer::analyzer::type_coercion::TypeCoercionRewriter;

/// An expression and the type it reads.
type Typed = (Expr, DataType);

/// Casts each `real` operand to `double precision` where the operand beside it is an integer or a `numeric`, before DataFusion coerces the operands, so DataFusion then reads the other side as a `double precision` too; a `BETWEEN` a float reads with an integer or `numeric` bound becomes its two comparisons, as PostgreSQL rewrites it, each widened apart, where DataFusion would coerce all three to one type. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct FloatWidening;

impl AnalyzerRule for FloatWidening {
    fn name(&self) -> &str {
        "sqlmetric_float_widening"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        if recursive(&plan)? {
            return plan
                .transform_up_with_subqueries(|plan: LogicalPlan| {
                    let schema: DFSchema = merge_schema(&plan.inputs());
                    plan.map_expressions(|expression: Expr| {
                        expression
                            .transform_up(|expression: Expr| rounded_once(expression, &schema))
                    })
                })
                .data();
        }
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            let rewritten: Transformed<LogicalPlan> =
                plan.map_expressions(|expression: Expr| {
                    let name = names.save(&expression);
                    let rewritten: Transformed<Expr> =
                        expression.transform_up(|expression: Expr| widened(expression, &schema))?;
                    Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
                })?;
            let changed: bool = rewritten.transformed;
            rewritten.map_data(|plan: LogicalPlan| retyped(plan, changed))
        })
        .data()
    }
}

/// `plan` with the columns its expressions and inputs now answer, so a column widened below it reads as `double precision` in the node above, through any alias or subquery between them, as DataFusion's own type coercion recomputes each node; a `UNION` with its branches' common types, which DataFusion keeps as planned when the branches keep their width; a `VALUES` whose rows `changed` built again from them, whose types decide its columns' as PostgreSQL's common type of each column does, since DataFusion keeps a `VALUES` node's columns as it planned them.
fn retyped(plan: LogicalPlan, changed: bool) -> Result<LogicalPlan> {
    match plan {
        LogicalPlan::Values(Values { values, .. }) if changed => {
            LogicalPlanBuilder::values(values)?.build()
        }
        LogicalPlan::Union(union) => TypeCoercionRewriter::coerce_union(union),
        plan => plan.recompute_schema(),
    }
}

/// Whether `plan` holds a recursive `WITH`, whose work table keeps the types its first term planned, so a widened recursive term would not fit it: such a plan is left as DataFusion plans it, but for its casts of a `numeric` to a float, which keep their type as `rounded_once` writes them.
fn recursive(plan: &LogicalPlan) -> Result<bool> {
    let mut found: bool = false;
    plan.apply_with_subqueries(|node: &LogicalPlan| {
        found = matches!(node, LogicalPlan::RecursiveQuery(_));
        Ok(match found {
            true => TreeNodeRecursion::Stop,
            false => TreeNodeRecursion::Continue,
        })
    })?;
    Ok(found)
}

/// `expression` with its `real` operands cast to `double precision` where an integer or a `numeric` meets them, and both sides of a comparison of a `numeric` with a float so cast.
fn widened(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    match expression {
        Expr::BinaryExpr(BinaryExpr { left, op, right }) if widens(op) => {
            let (left_type, right_type) = (read_type(&left, schema)?, read_type(&right, schema)?);
            let (left, right, changed) = match (left_type, right_type) {
                (Some(left_type), Some(right_type))
                    if compares(op) && numeric_beside_float(&left_type, &right_type) =>
                {
                    (
                        Box::new(float8(*left, &left_type)),
                        Box::new(float8(*right, &right_type)),
                        true,
                    )
                }
                (Some(DataType::Float32), Some(other)) if exact_number(&other) => {
                    (Box::new(double(*left)), right, true)
                }
                (Some(other), Some(DataType::Float32)) if exact_number(&other) => {
                    (left, Box::new(double(*right)), true)
                }
                _ => (left, right, false),
            };
            let expression: Expr = Expr::BinaryExpr(BinaryExpr { left, op, right });
            Ok(match changed {
                true => Transformed::yes(expression),
                false => Transformed::no(expression),
            })
        }
        Expr::InList(InList {
            expr,
            list,
            negated,
        }) => in_list(*expr, list, negated, schema),
        Expr::Between(Between {
            expr,
            negated,
            low,
            high,
        }) => between((*expr, *low, *high), negated, schema),
        Expr::InSubquery(InSubquery {
            expr,
            subquery,
            negated,
        }) => in_subquery(*expr, subquery, negated, schema),
        Expr::Case(case) if case.expr.is_some() => simple_case(case, schema),
        expression => rounded_once(expression, schema),
    }
}

/// `expression` with a cast of a `numeric` to a float written through the `numeric`'s text, as PostgreSQL 17's `numeric_float8` and `numeric_float4` cast it, which rounds once to the nearest float, where Arrow's cast divides a rounded mantissa and may round again, so `7649.5713346076580::float8` reads `7649.571334607657`; any other expression as it is.
fn rounded_once(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let Expr::Cast(Cast { expr, field }) = expression else {
        return Ok(Transformed::no(expression));
    };
    let text: Option<DataType> = match read_type(&expr, schema)? {
        Some(read) => numeric_text(&read, field.data_type()),
        None => None,
    };
    let text: Expr = match text {
        Some(text) => Expr::Cast(Cast::new(expr, text)),
        None => return Ok(Transformed::no(Expr::Cast(Cast { expr, field }))),
    };
    Ok(Transformed::yes(Expr::Cast(Cast {
        expr: Box::new(text),
        field,
    })))
}

/// `expr BETWEEN low AND high`, PostgreSQL 17's `expr >= low AND expr <= high`, written as those two comparisons, each resolved as `compared` resolves it, where a float meets an integer or a `numeric` among the three, as DataFusion would coerce all three to one type; `NOT BETWEEN` as `expr < low OR expr > high`. Any other `BETWEEN` is left to DataFusion.
fn between(
    (expr, low, high): (Expr, Expr, Expr),
    negated: bool,
    schema: &DFSchema,
) -> Result<Transformed<Expr>> {
    let types: [Option<DataType>; 3] = [
        read_type(&expr, schema)?,
        read_type(&low, schema)?,
        read_type(&high, schema)?,
    ];
    let [Some(read), Some(low_type), Some(high_type)] = types else {
        return Ok(Transformed::no(Expr::Between(Between::new(
            Box::new(expr),
            negated,
            Box::new(low),
            Box::new(high),
        ))));
    };
    let all: [&DataType; 3] = [&read, &low_type, &high_type];
    let mixed: bool =
        all.iter().any(|each| each.is_floating()) && all.iter().any(|each| exact_number(each));
    if !mixed {
        return Ok(Transformed::no(Expr::Between(Between::new(
            Box::new(expr),
            negated,
            Box::new(low),
            Box::new(high),
        ))));
    }
    let (above, below) = match negated {
        false => (Operator::GtEq, Operator::LtEq),
        true => (Operator::Lt, Operator::Gt),
    };
    let from: Expr = compared((expr.clone(), &read), above, (low, &low_type));
    let to: Expr = compared((expr, &read), below, (high, &high_type));
    Ok(Transformed::yes(match negated {
        false => from.and(to),
        true => from.or(to),
    }))
}

/// `expr IN (list)` as PostgreSQL 17's `transformAExprIn` builds it where a float meets an integer or a `numeric` in it, a NULL fitting any of them: the items that read a column, and a lone item that reads none, each compared with `=` apart, as a binary operator resolves; two or more items that read no column compared as `= ANY` of an array of their common type with `expr`, `real` unless a `double precision` is among them, by the operator between `expr`'s type and that one, so an integer `expr` compares with `real` items as a `double precision`; `NOT IN` as `<>` of each, joined with `AND`. Any other `IN` is left to DataFusion.
fn in_list(
    expr: Expr,
    list: Vec<Expr>,
    negated: bool,
    schema: &DFSchema,
) -> Result<Transformed<Expr>> {
    let mut types: Vec<DataType> = Vec::with_capacity(list.len() + 1);
    for item in std::iter::once(&expr).chain(&list) {
        let Some(read) = read_type(item, schema)? else {
            return Ok(Transformed::no(Expr::InList(InList::new(
                Box::new(expr),
                list,
                negated,
            ))));
        };
        types.push(read);
    }
    let numbers: bool = types
        .iter()
        .all(|read| exact_number(read) || read.is_floating() || read == &DataType::Null);
    let mixed: bool = types.iter().any(DataType::is_floating) && types.iter().any(exact_number);
    if !numbers || !mixed {
        return Ok(Transformed::no(Expr::InList(InList::new(
            Box::new(expr),
            list,
            negated,
        ))));
    }
    let (constants, columns): (Vec<Typed>, Vec<Typed>) = list
        .into_iter()
        .zip(types[1..].iter().cloned())
        .partition(|(item, _)| item.column_refs().is_empty());
    let (array, singles): (Vec<Typed>, Vec<Typed>) = match constants.len() > 1 {
        true => (constants, columns),
        false => (Vec::new(), constants.into_iter().chain(columns).collect()),
    };
    let op: Operator = match negated {
        false => Operator::Eq,
        true => Operator::NotEq,
    };
    let mut parts: Vec<Expr> = Vec::new();
    if !array.is_empty() {
        parts.push(array_comparison(&expr, &types[0], array, negated));
    }
    for (item, read) in singles {
        parts.push(compared((expr.clone(), &types[0]), op, (item, &read)));
    }
    let joined: Option<Expr> = parts
        .into_iter()
        .reduce(|joined: Expr, part: Expr| match negated {
            false => joined.or(part),
            true => joined.and(part),
        });
    Ok(match joined {
        Some(joined) => Transformed::yes(joined),
        None => Transformed::no(Expr::InList(InList::new(
            Box::new(expr),
            Vec::new(),
            negated,
        ))),
    })
}

/// `expr` compared with `items`, two or more that read no column, as PostgreSQL 17's `= ANY` of an array of their common type with `expr`, `read` its type: `double precision` when one of them is, `real` otherwise; an `expr` that is not a `real` meets `real` items as a `double precision`, as the operator between an integer and a `real` reads them.
fn array_comparison(expr: &Expr, read: &DataType, items: Vec<Typed>, negated: bool) -> Expr {
    let common: DataType = match read == &DataType::Float64
        || items.iter().any(|(_, each)| each == &DataType::Float64)
    {
        true => DataType::Float64,
        false => DataType::Float32,
    };
    let expr: Expr = match (read, &common) {
        (DataType::Float32, DataType::Float32) => expr.clone(),
        _ => float8(expr.clone(), read),
    };
    let items: Vec<Expr> = items
        .into_iter()
        .map(|(item, read)| match common {
            DataType::Float64 => float8(item, &read),
            _ => Expr::Cast(Cast::new(Box::new(item), common.clone())),
        })
        .collect();
    Expr::InList(InList::new(Box::new(expr), items, negated))
}

/// `expr IN (subquery)`, PostgreSQL 17's `expr = ANY (subquery)`, with the `=` resolved as `compared` resolves it: where a `real` meets an integer or a `numeric`, `expr` and the subquery's column both read as a `double precision`, where DataFusion would compare them as `real`. Any other is left to DataFusion.
fn in_subquery(
    expr: Expr,
    subquery: Subquery,
    negated: bool,
    schema: &DFSchema,
) -> Result<Transformed<Expr>> {
    let column: Option<DataType> = subquery
        .subquery
        .schema()
        .fields()
        .first()
        .map(|field| field.data_type().clone());
    let read: Option<DataType> = read_type(&expr, schema)?;
    let mixed: bool = match (read.clone(), column.clone()) {
        (Some(read), Some(other)) if numeric_beside_float(&read, &other) => true,
        (Some(DataType::Float32), Some(other)) | (Some(other), Some(DataType::Float32)) => {
            exact_number(&other)
        }
        _ => false,
    };
    if !mixed {
        return Ok(Transformed::no(Expr::InSubquery(InSubquery::new(
            Box::new(expr),
            subquery,
            negated,
        ))));
    }
    let (qualifier, field) = subquery.subquery.schema().qualified_field(0);
    let widened_column: Expr = float8(
        Expr::Column(Column::from((qualifier, field))),
        field.data_type(),
    )
    .alias(field.name());
    let plan: LogicalPlan = LogicalPlanBuilder::from(LogicalPlan::clone(&subquery.subquery))
        .project(vec![widened_column])?
        .build()?;
    let widened: Subquery = Subquery {
        subquery: Arc::new(plan),
        ..subquery
    };
    Ok(Transformed::yes(Expr::InSubquery(InSubquery::new(
        Box::new(match &read {
            Some(read) => float8(expr, read),
            None => double(expr),
        }),
        widened,
        negated,
    ))))
}

/// A simple `CASE operand WHEN value ...`, PostgreSQL 17's `operand = value` for each `WHEN`, written as those comparisons, each resolved as `compared` resolves it, where a `numeric` meets a float among the operand and a value, as DataFusion would read all of them at one type, a float as `numeric(30, 15)`. An operand that may answer differently each time it is read, or any other simple `CASE`, is left to DataFusion.
fn simple_case(case: Case, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let Some(operand) = case.expr.as_deref() else {
        return Ok(Transformed::no(Expr::Case(case)));
    };
    let Some(operand_type) = read_type(operand, schema)? else {
        return Ok(Transformed::no(Expr::Case(case)));
    };
    let mut values: Vec<DataType> = Vec::with_capacity(case.when_then_expr.len());
    for (value, _) in &case.when_then_expr {
        let Some(read) = read_type(value, schema)? else {
            return Ok(Transformed::no(Expr::Case(case)));
        };
        values.push(read);
    }
    let mixed: bool = values
        .iter()
        .any(|read| numeric_beside_float(&operand_type, read));
    if !mixed || operand.is_volatile() {
        return Ok(Transformed::no(Expr::Case(case)));
    }
    let operand: Expr = operand.clone();
    let mut when_then_expr: Vec<(Box<Expr>, Box<Expr>)> = Vec::new();
    for ((value, then), read) in case.when_then_expr.into_iter().zip(values) {
        let condition: Expr = compared(
            (operand.clone(), &operand_type),
            Operator::Eq,
            (*value, &read),
        );
        when_then_expr.push((Box::new(condition), then));
    }
    Ok(Transformed::yes(Expr::Case(Case {
        expr: None,
        when_then_expr,
        else_expr: case.else_expr,
    })))
}

/// `left op right`, a comparison, each with the type it reads, with a `real` beside an integer or a `numeric` read as a `double precision`, and a `numeric` beside a float read so with it, as `widened` reads them.
fn compared(
    (left, left_type): (Expr, &DataType),
    op: Operator,
    (right, right_type): (Expr, &DataType),
) -> Expr {
    let (left, right) = match (left_type, right_type) {
        (left_type, right_type) if numeric_beside_float(left_type, right_type) => {
            (float8(left, left_type), float8(right, right_type))
        }
        (DataType::Float32, other) if exact_number(other) => (double(left), right),
        (other, DataType::Float32) if exact_number(other) => (left, double(right)),
        _ => (left, right),
    };
    Expr::BinaryExpr(BinaryExpr::new(Box::new(left), op, Box::new(right)))
}

/// Whether PostgreSQL 17 resolves `op` between a `real` and an integer to an operator over `double precision`: arithmetic but `%`, which no float has, and the comparisons.
fn widens(op: Operator) -> bool {
    matches!(
        op,
        Operator::Plus
            | Operator::Minus
            | Operator::Multiply
            | Operator::Divide
            | Operator::Eq
            | Operator::NotEq
            | Operator::Lt
            | Operator::LtEq
            | Operator::Gt
            | Operator::GtEq
            | Operator::IsDistinctFrom
            | Operator::IsNotDistinctFrom
    )
}

/// The text type a `read` value passes through on its cast to `to`, when `read` is a `numeric`, or an array of them, and `to` a float, or an array of them: text, or an array of text.
fn numeric_text(read: &DataType, to: &DataType) -> Option<DataType> {
    match (read, to) {
        (DataType::Decimal128(..) | DataType::Decimal256(..), to) if to.is_floating() => {
            Some(DataType::Utf8)
        }
        (DataType::List(from), DataType::List(to)) => {
            let text: DataType = numeric_text(from.data_type(), to.data_type())?;
            Some(DataType::List(Arc::new(
                from.as_ref().clone().with_data_type(text),
            )))
        }
        (DataType::LargeList(from), DataType::LargeList(to)) => {
            let text: DataType = numeric_text(from.data_type(), to.data_type())?;
            Some(DataType::LargeList(Arc::new(
                from.as_ref().clone().with_data_type(text),
            )))
        }
        _ => None,
    }
}

/// Whether `op` compares, where PostgreSQL 17 reads a `numeric` beside a float as a `double precision`, through its `float8` and `float84` operators, since no float casts to `numeric` implicitly; DataFusion would read the float as `numeric(30, 15)`, rounding it to 15 places.
fn compares(op: Operator) -> bool {
    matches!(
        op,
        Operator::Eq
            | Operator::NotEq
            | Operator::Lt
            | Operator::LtEq
            | Operator::Gt
            | Operator::GtEq
            | Operator::IsDistinctFrom
            | Operator::IsNotDistinctFrom
    )
}

/// Whether one of `left` and `right` is a `numeric` and the other a float.
fn numeric_beside_float(left: &DataType, right: &DataType) -> bool {
    let numeric =
        |read: &DataType| matches!(read, DataType::Decimal128(..) | DataType::Decimal256(..));
    (numeric(left) && right.is_floating()) || (left.is_floating() && numeric(right))
}

/// Whether `read` is an integer or a `numeric`, which PostgreSQL 17 casts implicitly to `double precision`, its numbers' preferred type, where it meets a `real`.
fn exact_number(read: &DataType) -> bool {
    matches!(
        read,
        DataType::Int8
            | DataType::Int16
            | DataType::Int32
            | DataType::Int64
            | DataType::UInt8
            | DataType::UInt16
            | DataType::UInt32
            | DataType::UInt64
            | DataType::Decimal128(_, _)
            | DataType::Decimal256(_, _)
    )
}

/// The type `expression` reads in `schema`; none for a column `schema` lacks, an outer query's in a subquery.
fn read_type(expression: &Expr, schema: &DFSchema) -> Result<Option<DataType>> {
    match expression.get_type(schema) {
        Ok(read) => Ok(Some(read)),
        Err(DataFusionError::SchemaError(_, _)) => Ok(None),
        Err(error) => Err(error),
    }
}

/// `expression`, which reads `read`, cast to `double precision` as PostgreSQL 17 casts it: a `numeric` through its text, which rounds once to the nearest `double precision`, where Arrow's cast divides a rounded mantissa and may round again.
fn float8(expression: Expr, read: &DataType) -> Expr {
    match read {
        DataType::Decimal128(..) | DataType::Decimal256(..) => {
            double(Expr::Cast(Cast::new(Box::new(expression), DataType::Utf8)))
        }
        _ => double(expression),
    }
}

/// `expression` cast to `double precision`.
fn double(expression: Expr) -> Expr {
    Expr::Cast(Cast::new(Box::new(expression), DataType::Float64))
}
