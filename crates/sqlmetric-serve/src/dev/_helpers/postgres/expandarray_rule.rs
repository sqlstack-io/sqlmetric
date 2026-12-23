//! `information_schema._pg_expandarray(array)`, which Metabase and QuickSight call to read an index's key columns: a set-returning function, one row `(x, n)` per element and its position. DataFusion plans no set-returning function in a select list, so `_pg_expandarray` plans as one such row, so `(_pg_expandarray(a)).n` type-checks, and `ExpandArrays` answers each select list that calls it by unnesting the call's rows beneath it.

use std::sync::Arc;

use datafusion::arrow::array::{
    Array, ArrayRef, Int32Builder, Int64Array, Int64Builder, ListBuilder, StringArray,
    StructBuilder,
};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field, Fields};
use datafusion::common::config::ConfigOptions;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DataFusionError, Result, UnnestOptions};
use datafusion::logical_expr::expr::ScalarFunction;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{
    ColumnarValue, Expr, LogicalPlan, LogicalPlanBuilder, Projection, ScalarFunctionArgs,
    ScalarUDF, ScalarUDFImpl, Signature, Volatility,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::constants::{EXPAND_ARRAY, EXPAND_ARRAY_ROWS, EXPANDED_COLUMN};

/// `_pg_expandarray(array)` as planned, or its rows, `EXPAND_ARRAY_ROWS`, which `ExpandArrays` unnests: the array is a list of integers, or, as the bundled catalog holds an `int2vector` or `oidvector`, their text separated by spaces.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct ExpandArray {
    pub(crate) rows: bool,
    pub(crate) signature: Signature,
}

/// One row of `_pg_expandarray` over an array of `array`: an element, `x`, of the array's element type, as PostgreSQL types it, `smallint` for an index's `indkey`, and its position from 1, `n`. An array the catalog holds as text, as an `int2vector` or `oidvector` may be, gives `bigint` elements.
fn row_fields(array: &DataType) -> Fields {
    let element: DataType = match array {
        DataType::List(element)
        | DataType::LargeList(element)
        | DataType::FixedSizeList(element, _)
            if element.data_type().is_integer() =>
        {
            element.data_type().clone()
        }
        _ => DataType::Int64,
    };
    Fields::from(vec![
        Field::new("x", element, true),
        Field::new("n", DataType::Int32, true),
    ])
}

impl ScalarUDFImpl for ExpandArray {
    fn name(&self) -> &str {
        if self.rows {
            EXPAND_ARRAY_ROWS
        } else {
            EXPAND_ARRAY
        }
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        let array: &DataType = arg_types.first().unwrap_or(&DataType::Null);
        let row: DataType = DataType::Struct(row_fields(array));
        Ok(if self.rows {
            DataType::new_list(row, true)
        } else {
            row
        })
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        if !self.rows {
            return Err(DataFusionError::Execution(format!(
                "sqlmetric dev answers {EXPAND_ARRAY}() only in a select list, as Metabase calls it"
            )));
        }
        let arrays: ArrayRef = ColumnarValue::values_to_arrays(&args.args)?.remove(0);
        let mut rows: ListBuilder<StructBuilder> = ListBuilder::new(StructBuilder::from_fields(
            row_fields(&DataType::Null),
            arrays.len(),
        ));
        for index in 0..arrays.len() {
            if arrays.is_null(index) {
                rows.append_null();
                continue;
            }
            for (position, element) in elements(&arrays, index)?.into_iter().enumerate() {
                let row: &mut StructBuilder = rows.values();
                field_builder::<Int64Builder>(row, 0)?.append_option(element);
                field_builder::<Int32Builder>(row, 1)?
                    .append_value(i32::try_from(position + 1).unwrap_or(i32::MAX));
                row.append(true);
            }
            rows.append(true);
        }
        let rows: ArrayRef = Arc::new(rows.finish());
        Ok(ColumnarValue::Array(cast(
            &rows,
            args.return_field.data_type(),
        )?))
    }
}

/// The builder of field `index` of `row`.
fn field_builder<T: datafusion::arrow::array::ArrayBuilder>(
    row: &mut StructBuilder,
    index: usize,
) -> Result<&mut T> {
    row.field_builder::<T>(index).ok_or_else(|| {
        DataFusionError::Internal(format!("{EXPAND_ARRAY} row field {index} has another type"))
    })
}

/// The elements of the array at `index` of `arrays`, a list of integers or their text.
fn elements(arrays: &ArrayRef, index: usize) -> Result<Vec<Option<i64>>> {
    if let Some(texts) = arrays.as_any().downcast_ref::<StringArray>() {
        let mut found: Vec<Option<i64>> = Vec::new();
        for element in texts.value(index).split_whitespace() {
            found.push(Some(element.parse::<i64>().map_err(|error| {
                DataFusionError::Execution(format!(
                    "{EXPAND_ARRAY}() reads integers; {element:?} is not one: {error}"
                ))
            })?));
        }
        return Ok(found);
    }
    let list: ArrayRef = cast(arrays, &DataType::new_list(DataType::Int64, true))?;
    let list = datafusion::common::cast::as_list_array(&list)?;
    let values: ArrayRef = list.value(index);
    let values: &Int64Array = datafusion::common::cast::as_int64_array(&values)?;
    Ok(values.iter().collect())
}

/// Answers each select list that calls `_pg_expandarray`: every distinct call becomes a column of its rows, `EXPAND_ARRAY_ROWS`, which an unnest beneath the select list turns into one row per element, the calls side by side, as PostgreSQL runs set-returning functions in a select list. An empty or NULL array gives no row.
#[derive(Debug)]
pub(crate) struct ExpandArrays;

impl AnalyzerRule for ExpandArrays {
    fn name(&self) -> &str {
        "sqlmetric_expand_arrays"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| match plan {
            LogicalPlan::Projection(projection) => expanded(projection),
            other => Ok(Transformed::no(other)),
        })
        .data()
    }
}

/// `projection` with its `_pg_expandarray` calls answered from an unnest of their rows, or unchanged when it makes none.
fn expanded(projection: Projection) -> Result<Transformed<LogicalPlan>> {
    let mut calls: Vec<Expr> = Vec::new();
    for expression in &projection.expr {
        expression.apply(|inner: &Expr| {
            if is_expand_array(inner) && !calls.contains(inner) {
                calls.push(inner.clone());
            }
            Ok(datafusion::common::tree_node::TreeNodeRecursion::Continue)
        })?;
    }
    if calls.is_empty() {
        return Ok(Transformed::no(LogicalPlan::Projection(projection)));
    }
    let input: &LogicalPlan = projection.input.as_ref();
    let mut below: Vec<Expr> = input
        .schema()
        .columns()
        .into_iter()
        .map(Expr::Column)
        .collect();
    let mut columns: Vec<Column> = Vec::new();
    for (index, call) in calls.iter().enumerate() {
        let Expr::ScalarFunction(ScalarFunction { args, .. }) = call else {
            continue;
        };
        let name: String = format!("{EXPANDED_COLUMN}{index}");
        below.push(rows_of(args.clone()).alias(&name));
        columns.push(Column::from_name(name));
    }
    let unnested: LogicalPlan = LogicalPlanBuilder::from(Arc::unwrap_or_clone(projection.input))
        .project(below)?
        .unnest_columns_with_options(
            columns.clone(),
            UnnestOptions::new().with_preserve_nulls(false),
        )?
        .build()?;
    let names: NamePreserver = NamePreserver::new_for_projection();
    let mut rewritten: Vec<Expr> = Vec::new();
    for expression in projection.expr {
        let name = names.save(&expression);
        let replaced: Expr = expression
            .transform_up(|inner: Expr| {
                Ok(match calls.iter().position(|call: &Expr| *call == inner) {
                    Some(index) => Transformed::yes(Expr::Column(columns[index].clone())),
                    None => Transformed::no(inner),
                })
            })?
            .data;
        rewritten.push(name.restore(replaced));
    }
    Ok(Transformed::yes(LogicalPlan::Projection(
        Projection::try_new(rewritten, Arc::new(unnested))?,
    )))
}

fn is_expand_array(expression: &Expr) -> bool {
    matches!(expression, Expr::ScalarFunction(call) if call.func.name() == EXPAND_ARRAY)
}

/// The call of `EXPAND_ARRAY_ROWS` on `args`.
fn rows_of(args: Vec<Expr>) -> Expr {
    Expr::ScalarFunction(ScalarFunction::new_udf(
        Arc::new(ScalarUDF::new_from_impl(ExpandArray {
            rows: true,
            signature: Signature::any(1, Volatility::Immutable),
        })),
        args,
    ))
}
