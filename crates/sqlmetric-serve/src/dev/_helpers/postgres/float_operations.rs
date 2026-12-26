//! Floats computed and written as PostgreSQL 17's `float.c` computes and writes them, where DataFusion answers Infinity, 0, NaN or Rust's text. `FloatRange` computes each float `+`, `-`, `*` and `/` with `FloatOperation`, which refuses with 22003 an answer that leaves the float's range from operands inside it, as `float8pl`, `float8mi`, `float8mul` and `float8div` do. `FloatOperation` also answers `exp`, `ln`, `log`, `log10`, `power`, `pow`, `sqrt` and `cbrt`, with their 22003, 2201E and 2201F errors, and narrows a `double precision` cast to `real`, refusing one outside its range. `FloatOut` writes a float cast to text in its shortest exact form, as PostgreSQL writes it for an `extra_float_digits` of 1 or more; the statement guard refuses such a cast in a session with fewer.

use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, Float32Array, Float64Array, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Float32Type, Float64Type};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{DFSchema, DataFusionError, Result};
use datafusion::logical_expr::expr::{Case, Cast};
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::utils::{conjunction, merge_schema, split_conjunction_owned};
use datafusion::logical_expr::{
    BinaryExpr, ColumnarValue, Expr, ExprSchemable, Filter, LogicalPlan, Operator,
    ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature, Volatility, lit,
};
use datafusion::optimizer::AnalyzerRule;

use sqlmetric_engine::{Session, Value, float_operation, value_text};

use crate::dev::_helpers::postgres::numeric::{all_scalar, answered, refused};
use crate::dev::constants::{
    FLOAT_NARROWED, FLOAT_OPERATORS, FLOAT_OUT, RAISING_FLOAT_FUNCTIONS, SHORTEST_FLOAT_DIGITS,
};

/// Computes each float `+`, `-`, `*` and `/` with `FloatOperation`; see the module. It runs after DataFusion's coercion, so both operands are already the same float type. Each expression keeps its name.
#[derive(Debug)]
pub(crate) struct FloatRange;

impl AnalyzerRule for FloatRange {
    fn name(&self) -> &str {
        "sqlmetric_float_range"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let schema: DFSchema = merge_schema(&plan.inputs());
            let names: NamePreserver = NamePreserver::new(&plan);
            let computed: Transformed<LogicalPlan> = plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> = expression
                    .transform_up(|expression: Expr| Ok(computed(expression, &schema)))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })?;
            computed
                .transform_data(qualified)?
                .transform_data(|plan: LogicalPlan| {
                    let names: NamePreserver = NamePreserver::new(&plan);
                    plan.map_expressions(|expression: Expr| {
                        let name = names.save(&expression);
                        let rewritten: Transformed<Expr> = expression
                            .transform_up(|expression: Expr| guarded(expression, &schema))?;
                        Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
                    })
                })
        })
        .data()
    }
}

/// `expression`, a `+`, `-`, `*` or `/` of two floats, computed by `FloatOperation`; any other as it is, as is one reading a column `schema` lacks, an outer query's in a subquery.
fn computed(expression: Expr, schema: &DFSchema) -> Transformed<Expr> {
    let Expr::BinaryExpr(BinaryExpr { left, op, right }) = expression else {
        return Transformed::no(expression);
    };
    let operator: &str = match op {
        Operator::Plus => "+",
        Operator::Minus => "-",
        Operator::Multiply => "*",
        Operator::Divide => "/",
        _ => "",
    };
    let floats: bool = floating(&left, schema) && floating(&right, schema);
    match FLOAT_OPERATORS
        .iter()
        .find(|(_, computed): &&(&str, &str)| floats && *computed == operator)
    {
        Some((name, operation)) => {
            Transformed::yes(float_function(name, operation).call(vec![*left, *right]))
        }
        None => Transformed::no(Expr::BinaryExpr(BinaryExpr { left, op, right })),
    }
}

/// `plan`, a filter or a join, with the conditions of its `AND`ed list that cannot raise an error first, each list otherwise in its order, as PostgreSQL orders a scan's or join's conditions by cost, so a guard such as `x <> 0` in `1 / x > 1 AND x <> 0` is checked first; any other plan as it is. An `AND` elsewhere, as in the select list, is evaluated as written, as PostgreSQL evaluates it.
fn qualified(plan: LogicalPlan) -> Result<Transformed<LogicalPlan>> {
    match plan {
        LogicalPlan::Filter(filter) => match ordered(&filter.predicate)? {
            Some(predicate) => Ok(Transformed::yes(LogicalPlan::Filter(Filter::try_new(
                predicate,
                filter.input,
            )?))),
            None => Ok(Transformed::no(LogicalPlan::Filter(filter))),
        },
        LogicalPlan::Join(mut join) => {
            let Some(condition) = &join.filter else {
                return Ok(Transformed::no(LogicalPlan::Join(join)));
            };
            match ordered(condition)? {
                Some(condition) => {
                    join.filter = Some(condition);
                    Ok(Transformed::yes(LogicalPlan::Join(join)))
                }
                None => Ok(Transformed::no(LogicalPlan::Join(join))),
            }
        }
        other => Ok(Transformed::no(other)),
    }
}

/// `condition`'s `AND`ed conditions, those that cannot raise an error first, each group in its order; none when no condition that can raise precedes one that cannot.
fn ordered(condition: &Expr) -> Result<Option<Expr>> {
    let mut safe: Vec<Expr> = Vec::new();
    let mut raising: Vec<Expr> = Vec::new();
    let mut moved: bool = false;
    for part in split_conjunction_owned(condition.clone()) {
        match raises(&part)? {
            true => raising.push(part),
            false => {
                moved |= !raising.is_empty();
                safe.push(part);
            }
        }
    }
    if !moved {
        return Ok(None);
    }
    safe.extend(raising);
    Ok(conjunction(safe))
}

/// `expression` evaluated as PostgreSQL evaluates it where a part may raise an error, such as `x <> 0 AND 1 / x > 1`: the right side of an `AND` or `OR` only for the rows its left side does not settle, as `CASE WHEN l IS FALSE THEN false ELSE l AND r END`, and a `CASE`'s branches only for the rows that reach them. DataFusion evaluates both sides of an `AND` or `OR` over every row, and lowers a `CASE` answering a boolean to them, so either would raise the error for a row PostgreSQL never computes it for; each such `CASE` is therefore written over `int2`, cast back to `boolean` (`int2_case`). Any other expression as it is.
fn guarded(expression: Expr, schema: &DFSchema) -> Result<Transformed<Expr>> {
    let settled: Option<bool> = match &expression {
        Expr::BinaryExpr(BinaryExpr {
            op: Operator::And,
            right,
            ..
        }) if raises(right)? => Some(false),
        Expr::BinaryExpr(BinaryExpr {
            op: Operator::Or,
            right,
            ..
        }) if raises(right)? => Some(true),
        _ => None,
    };
    match (settled, &expression) {
        (Some(settled), Expr::BinaryExpr(BinaryExpr { left, .. })) => {
            let settles: Expr = match settled {
                true => left.as_ref().clone().is_true(),
                false => left.as_ref().clone().is_false(),
            };
            Ok(Transformed::yes(int2_case(Case::new(
                None,
                vec![(Box::new(settles), Box::new(lit(settled)))],
                Some(Box::new(expression)),
            ))?))
        }
        (None, Expr::Case(case))
            if matches!(expression.get_type(schema), Ok(DataType::Boolean))
                && branches_raise(case)? =>
        {
            Ok(Transformed::yes(int2_case(case.clone())?))
        }
        _ => Ok(Transformed::no(expression)),
    }
}

/// Whether a branch of `case` other than its first condition, which runs for every row, may raise an error.
fn branches_raise(case: &Case) -> Result<bool> {
    let mut parts: Vec<&Expr> = Vec::new();
    for (index, (when, then)) in case.when_then_expr.iter().enumerate() {
        if index > 0 {
            parts.push(when);
        }
        parts.push(then);
    }
    parts.extend(case.else_expr.as_deref());
    for part in parts {
        if raises(part)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `case`, answering a boolean, with each answer cast to `int2` and the whole cast back to `boolean`, so DataFusion keeps it a `CASE`, evaluating each branch only for its rows.
fn int2_case(case: Case) -> Result<Expr> {
    let small = |answer: Expr| Box::new(Expr::Cast(Cast::new(Box::new(answer), DataType::Int16)));
    let mut branches: Vec<(Box<Expr>, Box<Expr>)> = Vec::with_capacity(case.when_then_expr.len());
    for (when, then) in case.when_then_expr {
        branches.push((when, small(*then)));
    }
    let otherwise: Option<Box<Expr>> = case.else_expr.map(|otherwise: Box<Expr>| small(*otherwise));
    Ok(Expr::Cast(Cast::new(
        Box::new(Expr::Case(Case::new(case.expr, branches, otherwise))),
        DataType::Boolean,
    )))
}

/// Whether `expression` calls a float operation that can raise an error, or a float division's `sqlmetric_nonzero`.
fn raises(expression: &Expr) -> Result<bool> {
    expression.exists(|inner: &Expr| {
        Ok(matches!(
            inner,
            Expr::ScalarFunction(call) if RAISING_FLOAT_FUNCTIONS.contains(&call.func.name())
        ))
    })
}

/// Whether `expression` answers a float in `schema`.
fn floating(expression: &Expr, schema: &DFSchema) -> bool {
    match expression.get_type(schema) {
        Ok(data_type) => data_type.is_floating(),
        Err(_) => false,
    }
}

/// The `FloatOperation` named `name`, computing `operation`. It is declared volatile, though it is not, so DataFusion computes it only where the plan puts it: it moves no immutable part of a join's condition into the join's input, where it would run for every row of that input, including rows a guard such as `a.x <> 0 AND 1 / a.x < b.y` excludes and PostgreSQL never computes it for.
pub(crate) fn float_function(name: &'static str, operation: &'static str) -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(FloatOperation {
        signature: Signature::user_defined(Volatility::Volatile),
        name,
        operation,
    }))
}

/// `sqlmetric_float4`, which narrows a `double precision` to a `real`.
pub(crate) fn float_narrowed() -> Arc<ScalarUDF> {
    float_function(FLOAT_NARROWED.0, FLOAT_NARROWED.1)
}

/// A float operator or function, named `name`, computing `operation` as the engine's `float_operation` does: an operator in single precision when both its operands are `real`s, as PostgreSQL's `float4` operators compute, and a function in double precision, as PostgreSQL has each only over `double precision`; NULL when an argument is.
#[derive(Debug, Hash, PartialEq, Eq)]
struct FloatOperation {
    signature: Signature,
    name: &'static str,
    operation: &'static str,
}

impl FloatOperation {
    /// Whether it computes in single precision over arguments of `types`.
    fn single(&self, types: &[DataType]) -> bool {
        self.operation == FLOAT_NARROWED.1
            || (FLOAT_OPERATORS
                .iter()
                .any(|(name, _): &(&str, &str)| *name == self.name)
                && types
                    .iter()
                    .all(|data_type: &DataType| *data_type == DataType::Float32))
    }
}

impl ScalarUDFImpl for FloatOperation {
    fn name(&self) -> &str {
        self.name
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        if let Some(other) = arg_types
            .iter()
            .find(|data_type: &&DataType| !data_type.is_numeric() && !data_type.is_null())
        {
            return Err(DataFusionError::Plan(format!(
                "{} takes numbers, not {other}",
                self.name
            )));
        }
        let float: DataType = match self.single(arg_types) && self.operation != FLOAT_NARROWED.1 {
            true => DataType::Float32,
            false => DataType::Float64,
        };
        Ok(vec![float; arg_types.len()])
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        Ok(match self.single(arg_types) {
            true => DataType::Float32,
            false => DataType::Float64,
        })
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let types: Vec<DataType> = arrays
            .iter()
            .map(|array| array.data_type().clone())
            .collect();
        let single: bool = self.single(&types);
        let mut columns: Vec<ArrayRef> = Vec::with_capacity(arrays.len());
        for array in &arrays {
            columns.push(cast(array, &DataType::Float64)?);
        }
        let rows: usize = columns.first().map_or(0, |column: &ArrayRef| column.len());
        let mut answers: Vec<Option<f64>> = Vec::with_capacity(rows);
        for row in 0..rows {
            let mut operands: Vec<f64> = Vec::with_capacity(columns.len());
            for column in &columns {
                let column = column.as_primitive::<Float64Type>();
                if column.is_null(row) {
                    break;
                }
                operands.push(column.value(row));
            }
            if operands.len() < columns.len() {
                answers.push(None);
                continue;
            }
            match float_operation(self.operation, &operands, single) {
                Some(Ok(answer)) => answers.push(Some(answer)),
                Some(Err(error)) => return Err(refused(error.code, error.message)),
                None => {
                    return Err(DataFusionError::Internal(format!(
                        "{} cannot compute {} over {} arguments",
                        self.name,
                        self.operation,
                        operands.len()
                    )));
                }
            }
        }
        let answers: ArrayRef = match single {
            true => Arc::new(singles(&answers)),
            false => Arc::new(Float64Array::from(answers)),
        };
        answered(answers, scalar)
    }
}

/// `answers`, computed in single precision, as `real`s.
fn singles(answers: &[Option<f64>]) -> Float32Array {
    let mut singles: Vec<Option<f32>> = Vec::with_capacity(answers.len());
    for answer in answers {
        singles.push(answer.map(|answer: f64| answer as f32));
    }
    Float32Array::from(singles)
}

/// `sqlmetric_float_out`.
pub(crate) fn float_out() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(FloatOut {
        signature: Signature::any(1, Volatility::Immutable),
    }))
}

/// A `real` or `double precision` written as text, in its shortest exact form; see the module.
#[derive(Debug, Hash, PartialEq, Eq)]
struct FloatOut {
    signature: Signature,
}

impl ScalarUDFImpl for FloatOut {
    fn name(&self) -> &str {
        FLOAT_OUT
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = all_scalar(&args.args);
        let values: ArrayRef = ColumnarValue::values_to_arrays(&args.args)?.remove(0);
        let session: Session = Session {
            extra_float_digits: SHORTEST_FLOAT_DIGITS,
            time_zone: None,
            iso_styles: true,
            now: 0,
            statement_now: 0,
        };
        let texts: Vec<Option<String>> = match values.data_type() {
            DataType::Float32 => values
                .as_primitive::<Float32Type>()
                .iter()
                .map(|value: Option<f32>| {
                    value.and_then(|value: f32| value_text(&Value::Float4(value), &session))
                })
                .collect(),
            DataType::Float64 => values
                .as_primitive::<Float64Type>()
                .iter()
                .map(|value: Option<f64>| {
                    value.and_then(|value: f64| value_text(&Value::Float8(value), &session))
                })
                .collect(),
            other => {
                return Err(DataFusionError::Internal(format!(
                    "{FLOAT_OUT} writes a float, not {other}"
                )));
            }
        };
        answered(Arc::new(StringArray::from(texts)), scalar)
    }
}
