//! `PgCatalogWithArrays`: the bundled `pg_catalog`, with the integer array columns in `CATALOG_ARRAY_COLUMNS` as lists of integers, as PostgreSQL types them, where the bundled catalog holds their text, so `conkey[1]`, `attnum = ANY(conkey)`, `array_lower(conkey, 1)` and `unnest(conkey)` plan as they do in PostgreSQL. Arrays count from 1 in both, so no subscript changes meaning.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::array::{ArrayRef, Int64Builder, ListBuilder, StringArray};
use datafusion::arrow::compute::cast;
use datafusion::arrow::datatypes::{DataType, Field};
use datafusion::catalog::{SchemaProvider, TableProvider};
use datafusion::common::{Column, DataFusionError, Result};
use datafusion::datasource::{TableType, ViewTable, provider_as_source};
use datafusion::logical_expr::{
    ColumnarValue, Expr, LogicalPlan, LogicalPlanBuilder, ScalarFunctionArgs, ScalarUDF,
    ScalarUDFImpl, Signature, Volatility, cast as cast_expr,
};

use crate::dev::constants::{CATALOG_ARRAY_COLUMNS, CATALOG_INTEGERS};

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
            .any(|(relation, _, _)| relation.eq_ignore_ascii_case(name))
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

/// The column `column` of the bundled table `table`, read as a list of its element type when it is one of `CATALOG_ARRAY_COLUMNS`.
fn typed_column(table: &str, column: &str) -> Expr {
    let read: Expr = Expr::Column(Column::from_name(column));
    match CATALOG_ARRAY_COLUMNS
        .iter()
        .find(|(relation, name, _)| relation.eq_ignore_ascii_case(table) && *name == column)
    {
        Some((_, name, element)) => cast_expr(
            integers().call(vec![read]),
            DataType::new_list(element.clone(), true),
        )
        .alias(*name),
        None => read,
    }
}

/// The function reading an array column's text, `CATALOG_INTEGERS`.
fn integers() -> ScalarUDF {
    ScalarUDF::new_from_impl(CatalogIntegers {
        signature: Signature::exact(vec![DataType::Utf8], Volatility::Immutable),
    })
}

/// `CATALOG_INTEGERS(text)`: the integers of an array as the bundled catalog writes it, `[1, 2]`, as a list; NULL text answers NULL.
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
