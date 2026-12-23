//! `NumericDisplay`: a query's top-level `numeric` division and `avg` columns written with each row's display scale, as PostgreSQL writes them, such as `3.5000000000000000` for `7.0 / 2`. Each such column gets the row's scale beside it, from `numeric_div_scale` or `avg_scale`, through any sort or limit above it; a last projection writes each value as text at its scale, marked `NUMERIC_METADATA` for dev's `numeric` encoder, and drops the scales. Another top-level `Decimal256` is written at its column's scale when that is fewer than `NUMERIC_SCALE` places, as a `round(avg(x), 2)` is; one computed from a division's or an `avg`'s result, such as `(x / 3) * 3`, whose display scale dev does not carry, is written with as few places as hold its digits, so it reads as PostgreSQL's value without PostgreSQL's trailing zeros.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::array::{Array, ArrayRef, AsArray, Int32Array, StringArray};
use datafusion::arrow::datatypes::{DataType, Decimal256Type, Field, FieldRef, Int32Type};
use datafusion::common::config::ConfigOptions;
use datafusion::common::{Column, DFSchemaRef, DataFusionError, Result, ScalarValue};
use datafusion::logical_expr::expr::{AggregateFunction, ScalarFunction};
use datafusion::logical_expr::{
    Aggregate, AggregateUDF, ColumnarValue, Expr, ExprSchemable, Filter, Limit, LogicalPlan,
    Projection, ReturnFieldArgs, ScalarFunctionArgs, ScalarUDF, ScalarUDFImpl, Signature, Sort,
    Volatility, lit,
};
use datafusion::optimizer::AnalyzerRule;
use num_bigint::BigInt;

use crate::dev::_helpers::postgres::numeric::{NumericDivisionScale, PostgresAvg, exact};
use crate::dev::constants::{
    AVG, NUMERIC_DIVISION, NUMERIC_METADATA, NUMERIC_SCALE, SCALE_COLUMN_PREFIX,
};

/// Writes a query's top-level `numeric` division and `avg` columns with each row's display scale; see the module.
#[derive(Debug)]
pub(crate) struct NumericDisplay;

impl AnalyzerRule for NumericDisplay {
    fn name(&self) -> &str {
        "sqlmetric_numeric_display"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        if matches!(
            plan,
            LogicalPlan::Explain(_)
                | LogicalPlan::Analyze(_)
                | LogicalPlan::Dml(_)
                | LogicalPlan::Ddl(_)
                | LogicalPlan::Statement(_)
                | LogicalPlan::DescribeTable(_)
                | LogicalPlan::Copy(_)
        ) {
            return Ok(plan);
        }
        let original: DFSchemaRef = Arc::clone(plan.schema());
        let written: bool = original
            .fields()
            .iter()
            .any(|field: &FieldRef| matches!(field.data_type(), DataType::Decimal256(..)));
        if !written {
            return Ok(plan);
        }
        let (scaled, scales): (LogicalPlan, Vec<Option<Column>>) = with_scales(plan)?;
        let expressions: Vec<Expr> = original
            .iter()
            .zip(scales)
            .map(|((qualifier, field), scale)| {
                let column: Expr = Expr::Column(Column::new(qualifier.cloned(), field.name()));
                let scale: Option<Expr> = match (field.data_type(), scale) {
                    (DataType::Decimal256(..), Some(scale)) => Some(Expr::Column(scale)),
                    (DataType::Decimal256(_, places), None) if *places < NUMERIC_SCALE => {
                        Some(lit(i32::from(*places)))
                    }
                    (DataType::Decimal256(..), None) => Some(lit(ScalarValue::Int32(None))),
                    _ => None,
                };
                match scale {
                    Some(scale) => numeric_text()
                        .call(vec![column, scale])
                        .alias_qualified(qualifier.cloned(), field.name()),
                    None => column,
                }
            })
            .collect();
        Ok(LogicalPlan::Projection(Projection::try_new(
            expressions,
            Arc::new(scaled),
        )?))
    }
}

/// `plan` with each top-level division or `avg` column's scale added after its columns, through any sort, limit or HAVING filter, and, for each of its columns, the column holding its scale; `plan` as it is when it has none.
fn with_scales(plan: LogicalPlan) -> Result<(LogicalPlan, Vec<Option<Column>>)> {
    match plan {
        LogicalPlan::Sort(Sort { expr, input, fetch }) => {
            let (input, scales) = with_scales(Arc::unwrap_or_clone(input))?;
            Ok((
                LogicalPlan::Sort(Sort {
                    expr,
                    input: Arc::new(input),
                    fetch,
                }),
                scales,
            ))
        }
        LogicalPlan::Limit(Limit { skip, fetch, input }) => {
            let (input, scales) = with_scales(Arc::unwrap_or_clone(input))?;
            Ok((
                LogicalPlan::Limit(Limit {
                    skip,
                    fetch,
                    input: Arc::new(input),
                }),
                scales,
            ))
        }
        LogicalPlan::Projection(projection) => projection_scales(projection),
        other => {
            let columns: usize = other.schema().fields().len();
            Ok((other, vec![None; columns]))
        }
    }
}

/// `projection` with a scale column after its columns for each division it computes, each exact `avg` it selects from the aggregate beneath it, and each such column it selects from a projection, sort or limit beneath it, as a query ordered by a column it does not select is planned.
fn projection_scales(projection: Projection) -> Result<(LogicalPlan, Vec<Option<Column>>)> {
    let Projection { expr, input, .. } = projection;
    let (input, mut averages): (Arc<LogicalPlan>, HashMap<Column, Column>) = average_scales(input)?;
    let nested: bool = matches!(
        input.as_ref(),
        LogicalPlan::Projection(_) | LogicalPlan::Sort(_) | LogicalPlan::Limit(_)
    );
    let input: Arc<LogicalPlan> = match averages.is_empty() && nested {
        true => {
            let (inner, inner_scales) = with_scales(Arc::unwrap_or_clone(input))?;
            for (position, scale) in inner_scales.into_iter().enumerate() {
                if let Some(scale) = scale {
                    averages.insert(
                        Column::from(inner.schema().qualified_field(position)),
                        scale,
                    );
                }
            }
            Arc::new(inner)
        }
        false => input,
    };
    let mut scales: Vec<Option<Column>> = Vec::with_capacity(expr.len());
    let mut added: Vec<Expr> = Vec::new();
    for (position, expression) in expr.iter().enumerate() {
        let scale: Option<Expr> = match expression.clone().unalias() {
            Expr::ScalarFunction(ScalarFunction { func, args })
                if func.name() == NUMERIC_DIVISION =>
            {
                Some(division_scale().call(args))
            }
            Expr::Column(column) => averages.get(&column).cloned().map(Expr::Column),
            _ => None,
        };
        scales.push(scale.map(|scale: Expr| {
            let name: String = format!("{SCALE_COLUMN_PREFIX}{position}");
            added.push(scale.alias(name.as_str()));
            Column::from_name(name)
        }));
    }
    if added.is_empty() {
        return Ok((
            LogicalPlan::Projection(Projection::try_new(expr, input)?),
            scales,
        ));
    }
    let expressions: Vec<Expr> = expr.into_iter().chain(added).collect();
    Ok((
        LogicalPlan::Projection(Projection::try_new(expressions, input)?),
        scales,
    ))
}

/// `input` with an `avg_scale` after each exact `avg` of its aggregate, when it is one, through a HAVING filter; and each such `avg`'s column with the column of its scale.
fn average_scales(input: Arc<LogicalPlan>) -> Result<(Arc<LogicalPlan>, HashMap<Column, Column>)> {
    match Arc::unwrap_or_clone(input) {
        LogicalPlan::Filter(filter) => {
            let (scaled, averages) = average_scales(Arc::clone(&filter.input))?;
            Ok((
                Arc::new(LogicalPlan::Filter(Filter::try_new(
                    filter.predicate,
                    scaled,
                )?)),
                averages,
            ))
        }
        LogicalPlan::Aggregate(aggregate) => {
            let grouped: usize = aggregate.group_expr_len()?;
            let mut averages: HashMap<Column, Column> = HashMap::new();
            let mut added: Vec<Expr> = Vec::new();
            for (position, aggregated) in aggregate.aggr_expr.iter().enumerate() {
                let Expr::AggregateFunction(function) = aggregated.clone().unalias() else {
                    continue;
                };
                let averaged: bool = function.func.name() == AVG
                    && match function.params.args.as_slice() {
                        [argument] => argument
                            .get_type(aggregate.input.schema())
                            .is_ok_and(|data_type: DataType| exact(&data_type)),
                        _ => false,
                    };
                if !averaged {
                    continue;
                }
                let name: String = format!("{SCALE_COLUMN_PREFIX}avg_{position}");
                added.push(
                    Expr::AggregateFunction(AggregateFunction {
                        func: average_scale(),
                        params: function.params.clone(),
                    })
                    .alias(name.as_str()),
                );
                averages.insert(
                    Column::from(aggregate.schema.qualified_field(grouped + position)),
                    Column::from_name(name),
                );
            }
            if added.is_empty() {
                return Ok((Arc::new(LogicalPlan::Aggregate(aggregate)), averages));
            }
            let aggregated: Vec<Expr> = aggregate.aggr_expr.into_iter().chain(added).collect();
            Ok((
                Arc::new(LogicalPlan::Aggregate(Aggregate::try_new(
                    aggregate.input,
                    aggregate.group_expr,
                    aggregated,
                )?)),
                averages,
            ))
        }
        other => Ok((Arc::new(other), HashMap::new())),
    }
}

/// `sqlmetric_numeric_div_scale`.
fn division_scale() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericDivisionScale {
        signature: Signature::user_defined(Volatility::Immutable),
    }))
}

/// `sqlmetric_avg_scale`.
fn average_scale() -> Arc<AggregateUDF> {
    Arc::new(AggregateUDF::new_from_impl(PostgresAvg {
        signature: Signature::user_defined(Volatility::Immutable),
        scale: true,
    }))
}

/// `sqlmetric_numeric_text`.
fn numeric_text() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericText {
        signature: Signature::user_defined(Volatility::Immutable),
    }))
}

/// `sqlmetric_numeric_text(numeric, scale)`, a `Decimal256` written as PostgreSQL writes it at `scale` places, marked `NUMERIC_METADATA` for dev's `numeric` encoder.
#[derive(Debug, Hash, PartialEq, Eq)]
struct NumericText {
    signature: Signature,
}

impl ScalarUDFImpl for NumericText {
    fn name(&self) -> &str {
        "sqlmetric_numeric_text"
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn coerce_types(&self, arg_types: &[DataType]) -> Result<Vec<DataType>> {
        match arg_types {
            [value @ DataType::Decimal256(..), _] => Ok(vec![value.clone(), DataType::Int32]),
            _ => Err(DataFusionError::Plan(
                "sqlmetric_numeric_text takes a Decimal256 and a scale".to_string(),
            )),
        }
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::Utf8)
    }

    fn return_field_from_args(&self, _args: ReturnFieldArgs) -> Result<FieldRef> {
        Ok(Arc::new(
            Field::new(self.name(), DataType::Utf8, true).with_metadata(HashMap::from([(
                NUMERIC_METADATA.to_string(),
                String::new(),
            )])),
        ))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let scalar: bool = args
            .args
            .iter()
            .all(|arg: &ColumnarValue| matches!(arg, ColumnarValue::Scalar(_)));
        let arrays: Vec<ArrayRef> = ColumnarValue::values_to_arrays(&args.args)?;
        let held: u32 = match arrays[0].data_type() {
            DataType::Decimal256(_, places) => u32::from(places.max(&0).unsigned_abs()),
            _ => u32::from(NUMERIC_SCALE.unsigned_abs()),
        };
        let values = arrays[0].as_primitive::<Decimal256Type>();
        let scales: &Int32Array = arrays[1].as_primitive::<Int32Type>();
        let texts: StringArray = (0..values.len())
            .map(|row: usize| {
                if values.is_null(row) {
                    return None;
                }
                let digits: BigInt = BigInt::from_signed_bytes_le(&values.value(row).to_le_bytes());
                let scale: Option<u32> = match scales.is_null(row) {
                    true => None,
                    false => Some(u32::try_from(scales.value(row)).unwrap_or(held).min(held)),
                };
                Some(numeric_text_at(&digits, held, scale))
            })
            .collect();
        let texts: ArrayRef = Arc::new(texts);
        Ok(match scalar {
            true => ColumnarValue::Scalar(ScalarValue::try_from_array(&texts, 0)?),
            false => ColumnarValue::Array(texts),
        })
    }
}

/// `digits`, a number with `held` places, written as PostgreSQL writes it with `scale` places, or with as few as hold all its digits when `scale` is unknown; with all `held` places when dropping the others would change it.
pub(crate) fn numeric_text_at(digits: &BigInt, held: u32, scale: Option<u32>) -> String {
    let scale: u32 = scale.unwrap_or_else(|| {
        let ten: BigInt = BigInt::from(10);
        (0..held)
            .find(|places: &u32| (digits % ten.pow(held - places)) == BigInt::ZERO)
            .unwrap_or(held)
    });
    let dropped: BigInt = BigInt::from(10).pow(held - scale);
    let (digits, scale): (BigInt, u32) = match (digits % &dropped) == BigInt::ZERO {
        true => (digits / &dropped, scale),
        false => (digits.clone(), held),
    };
    let negative: bool = digits < BigInt::ZERO;
    let magnitude: String = digits.magnitude().to_string();
    let places: usize = usize::try_from(scale).unwrap_or(0);
    let padded: String = format!("{magnitude:0>width$}", width = places + 1);
    let (whole, fraction) = padded.split_at(padded.len() - places);
    let sign: &str = match negative {
        true => "-",
        false => "",
    };
    match fraction.is_empty() {
        true => format!("{sign}{whole}"),
        false => format!("{sign}{whole}.{fraction}"),
    }
}
