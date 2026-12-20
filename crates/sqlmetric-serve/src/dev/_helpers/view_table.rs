//! A semantic view as a table clients can list and describe.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{Field, Schema, SchemaRef};
use datafusion::catalog::{Session, TableProvider};
use datafusion::datasource::TableType;
use datafusion::error::{DataFusionError, Result};
use datafusion::logical_expr::Expr;
use datafusion::physical_plan::ExecutionPlan;

/// One semantic view's columns; reading its rows is refused until the server plans metric queries.
#[derive(Debug)]
pub(crate) struct ViewTable {
    /// The view's name.
    name: String,
    /// Its columns.
    schema: SchemaRef,
}

impl ViewTable {
    /// The table listing `fields` for the view `name`.
    pub(crate) fn new(name: &str, fields: Vec<Field>) -> Self {
        Self {
            name: name.to_owned(),
            schema: Arc::new(Schema::new(fields)),
        }
    }
}

#[async_trait]
impl TableProvider for ViewTable {
    fn schema(&self) -> SchemaRef {
        Arc::clone(&self.schema)
    }

    fn table_type(&self) -> TableType {
        TableType::Base
    }

    async fn scan(
        &self,
        _state: &dyn Session,
        _projection: Option<&Vec<usize>>,
        _filters: &[Expr],
        _limit: Option<usize>,
    ) -> Result<Arc<dyn ExecutionPlan>> {
        Err(DataFusionError::Plan(format!(
            "sqlmetric dev lists semantic view \"{}\" and its columns, but does not answer queries on it yet",
            self.name
        )))
    }
}
