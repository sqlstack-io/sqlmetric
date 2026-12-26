//! `NullifTypes`: `nullif(a, b)` of two numbers of different types answering the type PostgreSQL 17 gives it, the left operand's of the `=` it resolves between them, where DataFusion answers the type both coerce to, so `nullif(x, 0.1::float8)` of a `real` read `0.30000001192092896` and `nullif(3, 2.5)` read `3.0`.

use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, Result};
use datafusion::logical_expr::expr::{Cast, ScalarFunction};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{Expr, ExprSchemable, LogicalPlan, lit, when};
use datafusion::optimizer::AnalyzerRule;
use datafusion::scalar::ScalarValue;

/// The precision of a `numeric` holding any integer, as DataFusion reads a `bigint` as a `numeric`.
const INTEGER_DIGITS: u8 = 20;

/// Writes `nullif(a, b)` of two numbers of different types as PostgreSQL 17 defines it, `CASE WHEN a = b THEN NULL ELSE a END`, before DataFusion coerces it, so the comparison resolves as `=` does between them and the answer is `a` as `answered` types it. A call whose `a` may answer differently each time it is read, or whose types `answered` leaves to DataFusion, is left as it is. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct NullifTypes;

impl AnalyzerRule for NullifTypes {
    fn name(&self) -> &str {
        "sqlmetric_nullif_types"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            let rewritten: Transformed<LogicalPlan> =
                plan.map_expressions(|expression: Expr| {
                    let name = names.save(&expression);
                    let rewritten: Transformed<Expr> =
                        expression.transform_up(|expression: Expr| written(expression, &schema))?;
                    Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
                })?;
            rewritten.map_data(LogicalPlan::recompute_schema)
        })
        .data()
    }
}

/// `expression`, a `nullif` of two numbers of different types, as its `CASE`; any other as it is, as is one reading a column `schema` lacks, an outer query's in a subquery.
fn written(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let Expr::ScalarFunction(ScalarFunction { func, args }) = expression else {
        return Ok(Transformed::no(expression));
    };
    let answer: Option<Expr> = match (func.name(), args.as_slice()) {
        ("nullif", [first, second]) if !first.is_volatile() => {
            match (first.get_type(schema), second.get_type(schema)) {
                (Ok(left), Ok(right)) if left != right => answered(first, &left, &right),
                _ => None,
            }
        }
        _ => None,
    };
    match (answer, args.as_slice()) {
        (Some(answer), [first, second]) => Ok(Transformed::yes(
            when(first.clone().eq(second.clone()), lit(ScalarValue::Null)).otherwise(answer)?,
        )),
        _ => Ok(Transformed::no(Expr::ScalarFunction(ScalarFunction {
            func,
            args,
        }))),
    }
}

/// `first`, which reads `left`, as `nullif` answers it beside a `right`: as it is where PostgreSQL 17 resolves `=` with `left` on its left, between two integers, a float and an integer or float, or a `numeric` and an integer; a `numeric` of no places where an integer meets a `numeric`, and a `double precision` where it meets a float, as PostgreSQL compares them. None for any other pair, where PostgreSQL casts `first` to the type DataFusion coerces both to.
fn answered(first: &Expr, left: &DataType, right: &DataType) -> Option<Expr> {
    let decimal =
        |read: &DataType| matches!(read, DataType::Decimal128(..) | DataType::Decimal256(..));
    match (left, right) {
        (left, right)
            if (left.is_integer() && right.is_integer())
                || (left.is_floating() && (right.is_floating() || right.is_integer()))
                || (decimal(left) && right.is_integer()) =>
        {
            Some(first.clone())
        }
        (left, right) if left.is_integer() && decimal(right) => Some(Expr::Cast(Cast::new(
            Box::new(first.clone()),
            DataType::Decimal128(INTEGER_DIGITS, 0),
        ))),
        (left, right) if left.is_integer() && right.is_floating() => Some(Expr::Cast(Cast::new(
            Box::new(first.clone()),
            DataType::Float64,
        ))),
        _ => None,
    }
}
