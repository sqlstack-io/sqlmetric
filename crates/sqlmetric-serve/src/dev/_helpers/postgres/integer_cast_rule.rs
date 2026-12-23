//! `IntegerCastsRound`: a cast of a number with a fraction to an integer rounds, as PostgreSQL's does, where DataFusion's drops the fraction.

use std::sync::Arc;

use datafusion::arrow::array::{ArrayRef, Float64Array};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, DataFusionError, Result, ScalarValue};
use datafusion::functions::math::round;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{
    Cast, ColumnarValue, Expr, ExprSchemable, LogicalPlan, ScalarFunctionArgs, ScalarUDF,
    ScalarUDFImpl, Signature, Volatility,
};
use datafusion::optimizer::AnalyzerRule;

/// Rounds the number each cast to `smallint`, `integer` or `bigint` reads before the cast, as PostgreSQL does: a `numeric` with places, which a literal such as `2.5` is in PostgreSQL though DataFusion reads it as a `double precision`, to the nearest integer and halves away from zero, so 2.5 is 3; and any other `double precision` or `real` to the nearest even integer at a half, as PostgreSQL's `rint`, so 2.5 is 2. A fraction written in `VALUES` or selected in a subquery reaches the cast as a `double precision` column, so it rounds as one, where PostgreSQL's would be a `numeric`. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct IntegerCastsRound;

impl AnalyzerRule for IntegerCastsRound {
    fn name(&self) -> &str {
        "sqlmetric_integer_casts_round"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| rounded(expression, &schema))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `expression` with the number it casts to an integer rounded first, when that number can have a fraction. A number whose column `schema` lacks, an outer query's in a subquery, is left as written.
fn rounded(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let Expr::Cast(Cast { expr, field }) = expression else {
        return Ok(Transformed::no(expression));
    };
    let integer: bool = matches!(
        field.data_type(),
        DataType::Int16 | DataType::Int32 | DataType::Int64
    );
    let read: Option<DataType> = match expr.get_type(schema) {
        Ok(read) => Some(read),
        Err(DataFusionError::SchemaError(_, _)) => None,
        Err(error) => return Err(error),
    };
    let number: Option<Expr> = match read {
        Some(DataType::Decimal128(_, scale) | DataType::Decimal256(_, scale))
            if integer && scale > 0 =>
        {
            Some(round().call(vec![*expr.clone()]))
        }
        Some(DataType::Float64) if integer && numeric_literal(&expr) => {
            Some(round().call(vec![*expr.clone()]))
        }
        Some(DataType::Float16 | DataType::Float32 | DataType::Float64) if integer => {
            Some(round_half_even().call(vec![expr.clone().cast_to(&DataType::Float64, schema)?]))
        }
        _ => None,
    };
    Ok(match number {
        Some(number) => Transformed::yes(Expr::Cast(Cast {
            expr: Box::new(number),
            field,
        })),
        None => Transformed::no(Expr::Cast(Cast { expr, field })),
    })
}

/// Whether `expression` is a number written with a fraction, or its negation, which PostgreSQL reads as a `numeric`.
fn numeric_literal(expression: &Expr) -> bool {
    match expression {
        Expr::Literal(ScalarValue::Float64(_), _) => true,
        Expr::Negative(negated) => numeric_literal(negated),
        _ => false,
    }
}

/// `sqlmetric_round_half_even(double precision)`, the nearest integer, the even one at a half.
pub(crate) fn round_half_even() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(RoundHalfEven {
        signature: Signature::exact(vec![DataType::Float64], Volatility::Immutable),
    }))
}

/// Rounds a `double precision` to the nearest integer, and a half to the even one, as PostgreSQL's `rint` does before it casts one to an integer.
#[derive(Debug, Hash, PartialEq, Eq)]
struct RoundHalfEven {
    signature: Signature,
}

impl ScalarUDFImpl for RoundHalfEven {
    fn name(&self) -> &str {
        "sqlmetric_round_half_even"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Float64)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = matches!(args.args[0], ColumnarValue::Scalar(_));
        let numbers: ArrayRef = cast(
            &ColumnarValue::values_to_arrays(&args.args)?[0],
            &DataType::Float64,
        )?;
        let numbers: &Float64Array =
            numbers
                .as_any()
                .downcast_ref::<Float64Array>()
                .ok_or_else(|| {
                    DataFusionError::Internal(
                        "sqlmetric_round_half_even expects a double".to_owned(),
                    )
                })?;
        let rounded: ArrayRef = Arc::new(
            numbers
                .iter()
                .map(|number: Option<f64>| number.map(f64::round_ties_even))
                .collect::<Float64Array>(),
        );
        Ok(if scalar {
            ColumnarValue::Scalar(ScalarValue::try_from_array(&rounded, 0)?)
        } else {
            ColumnarValue::Array(rounded)
        })
    }
}
