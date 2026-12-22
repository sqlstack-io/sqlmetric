//! `RegprocCasts`: a cast of a `regproc` to text reads its function's name, as PostgreSQL's does, where DataFusion's would read the oid the catalog holds it as.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, Int32Array, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, FieldRef};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{
    Cast, ColumnarValue, Expr, ExprSchemable, LogicalPlan, ScalarFunctionArgs, ScalarUDF,
    ScalarUDFImpl, Signature, TryCast, Volatility,
};
use datafusion::optimizer::AnalyzerRule;
use datafusion_postgres::arrow_pg::datatypes::PG_OID_ALIAS_KEY;

use crate::dev::_helpers::postgres::recorded_catalog::function_name;
use crate::dev::constants::REGPROC;

/// Reads each `regproc` cast to text, such as `typinput::text`, as its function's name, so a filter such as `typinput::text = 'array_in'` compares names, as PostgreSQL's does. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct RegprocCasts;

impl AnalyzerRule for RegprocCasts {
    fn name(&self) -> &str {
        "sqlmetric_regproc_casts"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| named(expression, &schema))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `expression` reading a `regproc`'s function name, when it casts one to text.
fn named(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let (read, field, tried): (Box<Expr>, FieldRef, bool) = match expression {
        Expr::Cast(Cast { expr, field }) => (expr, field, false),
        Expr::TryCast(TryCast { expr, field }) => (expr, field, true),
        other => return Ok(Transformed::no(other)),
    };
    let textual: bool = matches!(
        field.data_type(),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View
    );
    if !textual || !is_regproc(&read, schema) {
        return Ok(Transformed::no(if tried {
            Expr::TryCast(TryCast { expr: read, field })
        } else {
            Expr::Cast(Cast { expr: read, field })
        }));
    }
    let value: Expr = regproc_text().call(vec![*read]);
    Ok(Transformed::yes(if tried {
        Expr::TryCast(TryCast {
            expr: Box::new(value),
            field,
        })
    } else {
        Expr::Cast(Cast {
            expr: Box::new(value),
            field,
        })
    }))
}

/// Whether `expression` reads a `regproc`: a column the catalog holds as one, or a cast to one. An outer query's column in a subquery, which `schema` lacks, is not.
fn is_regproc(expression: &Expr, schema: &DFSchema) -> bool {
    expression.to_field(schema).is_ok_and(|(_, field)| {
        field
            .metadata()
            .get(PG_OID_ALIAS_KEY)
            .is_some_and(|alias: &String| alias == REGPROC)
    })
}

/// `sqlmetric_regproc_text(regproc)`, the name of the function at an oid, as a `regproc` writes it.
fn regproc_text() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(RegprocText {
        signature: Signature::exact(vec![DataType::Int32], Volatility::Immutable),
    }))
}

/// Writes each oid as `function_name` does, and NULL as NULL.
#[derive(Debug, Hash, PartialEq, Eq)]
struct RegprocText {
    signature: Signature,
}

impl ScalarUDFImpl for RegprocText {
    fn name(&self) -> &str {
        "sqlmetric_regproc_text"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = matches!(args.args[0], ColumnarValue::Scalar(_));
        let oids: ArrayRef = cast(
            &ColumnarValue::values_to_arrays(&args.args)?[0],
            &DataType::Int32,
        )?;
        let oids: &Int32Array = oids.as_any().downcast_ref::<Int32Array>().ok_or_else(|| {
            DataFusionError::Internal("sqlmetric_regproc_text expects an oid".to_owned())
        })?;
        let names: ArrayRef = Arc::new(
            oids.iter()
                .map(|oid: Option<i32>| oid.map(function_name))
                .collect::<StringArray>(),
        );
        Ok(if scalar {
            ColumnarValue::Scalar(ScalarValue::try_from_array(&names, 0)?)
        } else {
            ColumnarValue::Array(names)
        })
    }
}
