//! `PgCatalogWithArrays`: the bundled `pg_catalog`, with the integer array and vector columns in `CATALOG_ARRAY_COLUMNS` as lists of integers, as PostgreSQL types them, where the bundled catalog holds their text, so `conkey[1]`, `attnum = ANY(indkey)`, `array_lower(conkey, 1)` and `unnest(indkey)` plan as they do in PostgreSQL. A vector, such as `indkey`, carries `SUBSCRIPTS_FROM_ZERO`, by which it is answered counting from 0: its subscripts, slices and comparisons with text by `PostgresExprPlanner`, its bounds and positions by `VectorPosition` and its text by `VectorText`. Each acts once however often a plan is optimized: the planner runs only on the statement's SQL, the bounds read the mark as they run, and the text it writes is no longer marked.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::array::{ArrayRef, Int64Builder, ListBuilder, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::compute::kernels::numeric::{add, sub};
use datafusion::arrow::datatypes::{DataType, Field};
use datafusion::catalog::{SchemaProvider, TableProvider};
use datafusion::common::config::ConfigOptions;
use datafusion::common::metadata::FieldMetadata;
use datafusion::common::tree_node::{Transformed, TransformedResult, TreeNode};
use datafusion::common::{Column, DFSchema, DataFusionError, Result, ScalarValue};
use datafusion::datasource::{TableType, ViewTable, provider_as_source};
use datafusion::functions_nested::expr_fn::array_to_string;
use datafusion::logical_expr::expr_rewriter::NamePreserver;
use datafusion::logical_expr::{
    Cast, ColumnarValue, Expr, ExprSchemable, LogicalPlan, LogicalPlanBuilder, ScalarFunctionArgs,
    ScalarUDF, ScalarUDFImpl, Signature, Volatility, cast as cast_expr, lit,
};
use datafusion::optimizer::AnalyzerRule;

use crate::dev::constants::{
    ARRAY_POSITION, CATALOG_ARRAY_COLUMNS, CATALOG_INTEGERS, SUBSCRIPTS_FROM_ZERO, VECTOR_CHOICES,
};
use crate::dev::models::CatalogArrayColumn;

/// The bundled `pg_catalog`, answering each table of `CATALOG_ARRAY_COLUMNS` with a view that reads its array columns as lists, while listing it with its own table type.
#[derive(Debug)]
pub(crate) struct PgCatalogWithArrays {
    pub(crate) catalog: Arc<dyn SchemaProvider>,
}

#[async_trait]
impl SchemaProvider for PgCatalogWithArrays {
    fn table_names(&self) -> Vec<String> {
        self.catalog.table_names()
    }

    async fn table(&self, name: &str) -> Result<Option<Arc<dyn TableProvider>>> {
        let Some(table) = self.catalog.table(name).await? else {
            return Ok(None);
        };
        if !CATALOG_ARRAY_COLUMNS
            .iter()
            .any(|array: &CatalogArrayColumn| array.table.eq_ignore_ascii_case(name))
        {
            return Ok(Some(table));
        }
        let schema = table.schema();
        let projection: Vec<Expr> = schema
            .fields()
            .iter()
            .map(|field: &Arc<Field>| typed_column(name, field.name()))
            .collect();
        let plan: LogicalPlan = LogicalPlanBuilder::scan(name, provider_as_source(table), None)?
            .project(projection)?
            .build()?;
        Ok(Some(Arc::new(ViewTable::new(plan, None))))
    }

    async fn table_type(&self, name: &str) -> Result<Option<TableType>> {
        self.catalog.table_type(name).await
    }

    fn table_exist(&self, name: &str) -> bool {
        self.catalog.table_exist(name)
    }
}

/// The column `column` of the bundled table `table`, read as a list of its element type when it is one of `CATALOG_ARRAY_COLUMNS`, marked `SUBSCRIPTS_FROM_ZERO` when it is a vector.
fn typed_column(table: &str, column: &str) -> Expr {
    let read: Expr = Expr::Column(Column::from_name(column));
    let Some(array) = CATALOG_ARRAY_COLUMNS
        .iter()
        .find(|array: &&CatalogArrayColumn| {
            array.table.eq_ignore_ascii_case(table) && array.column == column
        })
    else {
        return read;
    };
    cast_expr(
        integers().call(vec![read]),
        DataType::new_list(array.element.clone(), true),
    )
    .alias_with_metadata(
        array.column,
        array.vector.then(|| {
            FieldMetadata::from(BTreeMap::from([(
                SUBSCRIPTS_FROM_ZERO.to_string(),
                "true".to_string(),
            )]))
        }),
    )
}

/// Whether `field` is a vector, answered counting from 0.
pub(crate) fn is_vector_field(field: &Field) -> bool {
    field.metadata().contains_key(SUBSCRIPTS_FROM_ZERO)
}

/// Whether `expression` reads a vector of `schema`, under its name or another, or chooses among vectors, as `CASE`, `coalesce` and `nullif` do, which do not carry the mark.
pub(crate) fn is_vector(expression: &Expr, schema: &DFSchema) -> bool {
    match expression {
        Expr::Case(case) => {
            case.when_then_expr
                .iter()
                .any(|(_, then)| is_vector(then, schema))
                || case
                    .else_expr
                    .as_ref()
                    .is_some_and(|otherwise| is_vector(otherwise, schema))
        }
        Expr::ScalarFunction(call) if VECTOR_CHOICES.contains(&call.func.name()) => call
            .args
            .first()
            .is_some_and(|first| is_vector(first, schema)),
        other => other
            .to_field(schema)
            .is_ok_and(|(_, field)| is_vector_field(&field)),
    }
}

/// The function reading an array column's text, `CATALOG_INTEGERS`.
fn integers() -> ScalarUDF {
    ScalarUDF::new_from_impl(CatalogIntegers {
        signature: Signature::exact(vec![DataType::Utf8], Volatility::Immutable),
    })
}

/// `CATALOG_INTEGERS(text)`: the integers of an array or vector as the bundled catalog writes it, `[1, 2]` or `1 2`, as a list; NULL text answers NULL.
#[derive(Debug, Hash, PartialEq, Eq)]
struct CatalogIntegers {
    signature: Signature,
}

impl ScalarUDFImpl for CatalogIntegers {
    fn name(&self) -> &str {
        CATALOG_INTEGERS
    }

    fn signature(&self) -> &Signature {
        &self.signature
    }

    fn return_type(&self, _arg_types: &[DataType]) -> Result<DataType> {
        Ok(DataType::new_list(DataType::Int64, true))
    }

    fn invoke_with_args(&self, args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let texts: ArrayRef = ColumnarValue::values_to_arrays(&args.args)?.remove(0);
        let texts: ArrayRef = cast(&texts, &DataType::Utf8)?;
        let texts: &StringArray = datafusion::common::cast::as_string_array(&texts)?;
        let mut lists: ListBuilder<Int64Builder> = ListBuilder::new(Int64Builder::new());
        for text in texts {
            let Some(text) = text else {
                lists.append_null();
                continue;
            };
            for element in text
                .split(|c: char| c.is_whitespace() || matches!(c, ',' | '[' | ']' | '{' | '}'))
                .filter(|element: &&str| !element.is_empty())
            {
                lists
                    .values()
                    .append_value(element.parse::<i64>().map_err(|error| {
                        DataFusionError::Execution(format!(
                            "{CATALOG_INTEGERS}() reads integers; {element:?} is not one: {error}"
                        ))
                    })?);
            }
            lists.append(true);
        }
        Ok(ColumnarValue::Array(Arc::new(lists.finish())))
    }
}

/// A function of `VECTOR_POSITIONS`, `position`, answering a position in a vector counting from 0, as PostgreSQL does, by its argument's mark as it runs, and reading `array_position`'s start from 0 too. A vector chosen by `CASE` or `coalesce` has lost the mark and is answered counting from 1, though its subscripts count from 0; and a `UNION` of a vector with another integer array marks both, so the other's rows count from 0 as well.
#[derive(Debug, Hash, PartialEq, Eq)]
pub(crate) struct VectorPosition {
    pub(crate) position: Arc<ScalarUDF>,
}

impl ScalarUDFImpl for VectorPosition {
    fn name(&self) -> &str {
        self.position.name()
    }

    fn signature(&self) -> &Signature {
        self.position.signature()
    }

    fn return_type(&self, arg_types: &[DataType]) -> Result<DataType> {
        self.position.return_type(arg_types)
    }

    fn invoke_with_args(&self, mut args: ScalarFunctionArgs) -> Result<ColumnarValue> {
        let vector: bool = args
            .arg_fields
            .first()
            .is_some_and(|field| is_vector_field(field));
        let rows: usize = args.number_rows;
        if vector
            && self.name() == ARRAY_POSITION
            && let Some(start) = args.args.get_mut(2)
        {
            let one: ScalarValue = ScalarValue::new_one(&start.data_type())?;
            *start = match start {
                ColumnarValue::Scalar(position) => ColumnarValue::Scalar(position.add(one)?),
                ColumnarValue::Array(positions) => {
                    ColumnarValue::Array(add(positions, &one.to_scalar()?)?)
                }
            };
        }
        let positions: ColumnarValue = self.position.invoke_with_args(args)?;
        if !vector {
            return Ok(positions);
        }
        let positions: ArrayRef = positions.into_array(rows)?;
        let one: ScalarValue = ScalarValue::new_one(positions.data_type())?;
        Ok(ColumnarValue::Array(sub(&positions, &one.to_scalar()?)?))
    }
}

/// Writes a vector cast to text as PostgreSQL writes it, its elements separated by spaces, such as `1 2`.
#[derive(Debug)]
pub(crate) struct VectorText;

impl AnalyzerRule for VectorText {
    fn name(&self) -> &str {
        "sqlmetric_vector_text"
    }

    fn analyze(&self, plan: LogicalPlan, _config: &ConfigOptions) -> Result<LogicalPlan> {
        plan.transform_up_with_subqueries(|plan: LogicalPlan| {
            let mut schema: DFSchema = DFSchema::empty();
            for input in plan.inputs() {
                schema.merge(input.schema());
            }
            let names: NamePreserver = NamePreserver::new(&plan);
            plan.map_expressions(|expression: Expr| {
                let name = names.save(&expression);
                let rewritten: Transformed<Expr> =
                    expression.transform_up(|expression: Expr| Ok(as_text(expression, &schema)))?;
                Ok(rewritten.update_data(|expression: Expr| name.restore(expression)))
            })
        })
        .data()
    }
}

/// `expression` writing its vector as PostgreSQL does, when it casts a vector of `schema` to text.
fn as_text(expression: Expr, schema: &DFSchema) -> Transformed<Expr> {
    match expression {
        Expr::Cast(Cast { expr, field })
            if matches!(
                field.data_type(),
                DataType::Utf8 | DataType::Utf8View | DataType::LargeUtf8
            ) && is_vector(&expr, schema) =>
        {
            Transformed::yes(Expr::Cast(Cast {
                expr: Box::new(array_to_string(*expr, lit(" "))),
                field,
            }))
        }
        other => Transformed::no(other),
    }
}
