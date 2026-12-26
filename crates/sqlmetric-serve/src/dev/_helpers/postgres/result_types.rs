//! `ResultTypes`: functions answer PostgreSQL's type where DataFusion's differs: `sum` of a `bigint` a `numeric`, where DataFusion's `bigint` wraps past 2^63, `now()` and `date_trunc` of a `date` a `timestamp with time zone`, where DataFusion's answer a `timestamp`; a `timestamp`, `time`, `interval` or float cast to text is written as PostgreSQL writes it, and a `double precision` cast to `real` narrowed as PostgreSQL narrows it, refused outside its range.

use datafusion::arrow::datatypes::{DECIMAL128_MAX_PRECISION, DataType, TimeUnit};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, DataFusionError, Result};
use datafusion::logical_expr::expr::{AggregateFunction, ScalarFunction, WindowFunction};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{Cast, Expr, ExprSchemable, LogicalPlan, WindowFunctionDefinition};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::_helpers::postgres::float_operations::{float_narrowed, float_out};
use crate::dev::_helpers::postgres::temporal_text::{temporal_text, writes_temporal};
use crate::dev::constants::{DATE_TRUNC, NOW, SUM, UTC};

/// Casts the `bigint` each `sum`, aggregate or window, reads to a `numeric` with no places, so the sum answers a `numeric` that holds it exactly, and the `date` each `date_trunc` reads to a `timestamp with time zone` at its midnight in UTC, as PostgreSQL's does in the UTC sessions dev runs. Each expression keeps its name, and each plan node's columns, above one too, take the types its expressions now answer.
#[derive(Debug)]
pub(crate) struct ResultTypes;

impl AnalyzerRule for ResultTypes {
    fn name(&self) -> &str {
        "sqlmetric_result_types"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            let widened: Transformed<LogicalPlan> = plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| widened(expression, &schema))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })?;
            widened.map_data(LogicalPlan::recompute_schema)
        })
        .data()
    }
}

/// `expression`, a `sum` of a `bigint` reading it as a `numeric` with no places, `now()` answering a `timestamp with time zone`, a `date_trunc` of a `date` reading it as one; any other as it is. An argument whose column `schema` lacks, an outer query's in a subquery, is left as written.
fn widened(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let numeric: DataType = DataType::Decimal128(DECIMAL128_MAX_PRECISION, 0);
    let widen = |args: &[Expr]| -> Result<Option<Vec<Expr>>> {
        let [argument] = args else {
            return Ok(None);
        };
        match argument.get_type(schema) {
            Ok(DataType::Int64 | DataType::UInt64) => {
                Ok(Some(vec![argument.clone().cast_to(&numeric, schema)?]))
            }
            Ok(_) | Err(DataFusionError::SchemaError(_, _)) => Ok(None),
            Err(error) => Err(error),
        }
    };
    match expression {
        Expr::AggregateFunction(AggregateFunction { func, params }) if func.name() == SUM => {
            match widen(&params.args)? {
                Some(args) => {
                    let mut params = params;
                    params.args = args;
                    Ok(Transformed::yes(Expr::AggregateFunction(
                        AggregateFunction { func, params },
                    )))
                }
                None => Ok(Transformed::no(Expr::AggregateFunction(
                    AggregateFunction { func, params },
                ))),
            }
        }
        Expr::WindowFunction(window) if matches!(&window.fun, WindowFunctionDefinition::AggregateUDF(func) if func.name() == SUM) => {
            match widen(&window.params.args)? {
                Some(args) => {
                    let mut widened: WindowFunction = *window;
                    widened.params.args = args;
                    Ok(Transformed::yes(Expr::WindowFunction(Box::new(widened))))
                }
                None => Ok(Transformed::no(Expr::WindowFunction(window))),
            }
        }
        Expr::ScalarFunction(ScalarFunction { ref func, .. })
            if func.name() == NOW
                && matches!(
                    expression.get_type(schema),
                    Ok(DataType::Timestamp(_, None))
                ) =>
        {
            let zoned: DataType = DataType::Timestamp(TimeUnit::Microsecond, Some(UTC.into()));
            Ok(Transformed::yes(expression.cast_to(&zoned, schema)?))
        }
        Expr::ScalarFunction(ScalarFunction { func, args }) if func.name() == DATE_TRUNC => {
            let date: Option<Expr> = match args.get(1) {
                Some(Expr::Cast(Cast { expr, .. })) => Some(expr.as_ref().clone()),
                Some(argument) => Some(argument.clone()),
                None => None,
            }
            .filter(|argument: &Expr| {
                matches!(
                    argument.get_type(schema),
                    Ok(DataType::Date32 | DataType::Date64)
                )
            });
            match date {
                Some(date) => {
                    let zoned: DataType =
                        DataType::Timestamp(TimeUnit::Microsecond, Some(UTC.into()));
                    let args: Vec<Expr> = vec![args[0].clone(), date.cast_to(&zoned, schema)?];
                    Ok(Transformed::yes(Expr::ScalarFunction(ScalarFunction {
                        func,
                        args,
                    })))
                }
                None => Ok(Transformed::no(Expr::ScalarFunction(ScalarFunction {
                    func,
                    args,
                }))),
            }
        }
        Expr::Cast(Cast { expr, field })
            if field.data_type() == &DataType::Float32
                && matches!(expr.get_type(schema), Ok(DataType::Float64)) =>
        {
            Ok(Transformed::yes(float_narrowed().call(vec![*expr])))
        }
        Expr::Cast(Cast { expr, field })
            if matches!(
                field.data_type(),
                DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
            ) && expr.get_type(schema).is_ok_and(|data_type: DataType| {
                writes_temporal(&data_type) || data_type.is_floating()
            }) =>
        {
            let written: Expr = match expr.get_type(schema)?.is_floating() {
                true => float_out().call(vec![*expr]),
                false => temporal_text().call(vec![*expr]),
            };
            Ok(Transformed::yes(match field.data_type() {
                DataType::Utf8 => written,
                other => written.cast_to(other, schema)?,
            }))
        }
        other => Ok(Transformed::no(other)),
    }
}
