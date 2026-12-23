//! `FloatTextCasts`: text cast to `real` or `double precision` is read as PostgreSQL reads it, refused with 22003 when its value is beyond the type's range, as `1e400` is, or rounds to zero though it is not, as `1e-400` does, where DataFusion answers Infinity or 0; and with 22P02 when it is no number.

use std::num::FpCategory;
use std::sync::Arc;

use datafusion::arrow::array::{ArrayRef, AsArray, Float64Array};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::DataType;
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, DataFusionError, Result};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::merge_schema;
use datafusion::logical_expr::{
    Cast, ColumnarValue, Expr, ExprSchemable, LogicalPlan, ScalarFunctionArgs, ScalarUDF,
    ScalarUDFImpl, Signature, Volatility,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused};
use crate::dev::constants::{
    FLOAT_TEXT, INVALID_TEXT_REPRESENTATION, NUMERIC_SPECIAL_VALUES, NUMERIC_VALUE_OUT_OF_RANGE,
};

/// Reads each cast of text to a float with `sqlmetric_float_text`; see the module. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct FloatTextCasts;

impl AnalyzerRule for FloatTextCasts {
    fn name(&self) -> &str {
        "sqlmetric_float_text_casts"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> = expression
                    .transform_up(|expression: Expr| read_as_float(expression, &schema))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `expression`, a cast of text to a float, as `sqlmetric_float_text` of the text; any other expression as it is. Text whose column `schema` lacks, an outer query's in a subquery, is left as written.
fn read_as_float(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let Expr::Cast(Cast { expr, field }) = expression else {
        return Ok(Transformed::no(expression));
    };
    let single: bool = match field.data_type() {
        DataType::Float32 => true,
        DataType::Float64 => false,
        _ => return Ok(Transformed::no(Expr::Cast(Cast { expr, field }))),
    };
    let read: Option<DataType> = match expr.get_type(schema) {
        Ok(read) => Some(read),
        Err(DataFusionError::SchemaError(_, _)) => None,
        Err(error) => return Err(error),
    };
    match read {
        Some(DataType::Utf8 | DataType::Utf8View | DataType::LargeUtf8) => Ok(Transformed::yes(
            Arc::new(ScalarUDF::new_from_impl(FloatText {
                signature: Signature::any(1, Volatility::Immutable),
                single,
            }))
            .call(vec![*expr]),
        )),
        _ => Ok(Transformed::no(Expr::Cast(Cast { expr, field }))),
    }
}

/// `sqlmetric_float_text(text)`: the `double precision`, or the `real` when `single`, PostgreSQL reads `text` as; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
struct FloatText {
    signature: Signature,
    single: bool,
}

impl ScalarUDFImpl for FloatText {
    fn name(&self) -> &str {
        FLOAT_TEXT
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(match self.single {
            true => DataType::Float32,
            false => DataType::Float64,
        })
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let texts: ArrayRef = cast(
            &ColumnarValue::values_to_arrays(&args.args)?[0],
            &DataType::Utf8,
        )?;
        let mut values: Vec<Option<f64>> = Vec::with_capacity(texts.len());
        for text in texts.as_string::<i32>() {
            values.push(text.map(|text: &str| self.read(text)).transpose()?);
        }
        let doubles: ArrayRef = Arc::new(Float64Array::from(values));
        let floats: ArrayRef = cast(&doubles, &self.return_type(&[])?)?;
        answered(floats, scalar)
    }
}

impl FloatText {
    /// `text` as PostgreSQL reads it as this float, around spaces, as a `double precision` holding a `real`'s value when this is one, so casting it to a `real` is exact; refused with 22003 beyond the type's range or when it rounds to zero though it is not, and with 22P02 when it is no number.
    fn read(&self, text: &str) -> Result<f64> {
        let type_name: &str = match self.single {
            true => "real",
            false => "double precision",
        };
        let trimmed: &str = text.trim();
        let parsed: Result<f64, std::num::ParseFloatError> = match self.single {
            true => trimmed.parse::<f32>().map(f64::from),
            false => trimmed.parse::<f64>(),
        };
        let Ok(value) = parsed else {
            return Err(refused(
                INVALID_TEXT_REPRESENTATION,
                format!("invalid input syntax for type {type_name}: \"{text}\""),
            ));
        };
        let infinite_word: bool = NUMERIC_SPECIAL_VALUES.iter().any(|word: &&str| {
            trimmed
                .trim_start_matches(['+', '-'])
                .eq_ignore_ascii_case(word)
        });
        let mantissa: &str = trimmed.split(['e', 'E']).next().unwrap_or(trimmed);
        let nonzero: bool = mantissa
            .bytes()
            .any(|byte: u8| (b'1'..=b'9').contains(&byte));
        if (!value.is_finite() && !infinite_word)
            || (value.classify() == FpCategory::Zero && nonzero)
        {
            return Err(refused(
                NUMERIC_VALUE_OUT_OF_RANGE,
                format!("\"{text}\" is out of range for type {type_name}"),
            ));
        }
        Ok(value)
    }
}
