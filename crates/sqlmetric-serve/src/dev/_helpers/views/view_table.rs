//! A semantic view as a table clients can list, describe and aggregate.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::arrow::datatypes::{Field, Fields, Schema, SchemaRef};
use datafusion::catalog::{Session, TableProvider};
use datafusion::datasource::TableType;
use datafusion::error::{DataFusionError, Result};
use datafusion::logical_expr::Expr;
use datafusion::physical_plan::ExecutionPlan;

/// One semantic view's columns. Its rows are never read: the pushdown rule answers each aggregate over it with one metric query, and any other read is refused here.
#[derive(Debug, Clone)]
pub(crate) struct ViewTable {
    /// The view's name.
    pub(crate) name: String,
    /// The columns holding metrics; every other column is a dimension.
    pub(crate) metrics: Vec<String>,
    /// Its columns.
    schema: SchemaRef,
}

impl ViewTable {
    /// The table listing `fields` for the view `name`, of which `metrics` are its metrics.
    pub(crate) fn new(name: &str, fields: Vec<Field>, metrics: &[String]) -> Self {
        let metrics: Vec<String> = fields
            .iter()
            .map(|field| field.name().clone())
            .filter(|column| metrics.contains(column))
            .collect();
        Self {
            name: name.to_owned(),
            metrics,
            schema: Arc::new(Schema::new(fields)),
        }
    }

    /// Whether the view lists `column` as a dimension.
    pub(crate) fn is_dimension(&self, column: &str) -> bool {
        !self.is_metric(column) && self.field(column).is_some()
    }

    /// Whether the view lists `column` as a metric.
    pub(crate) fn is_metric(&self, column: &str) -> bool {
        self.metrics.iter().any(|metric| metric == column)
    }

    /// Its listed columns, in order.
    pub(crate) fn fields(&self) -> &Fields {
        self.schema.fields()
    }

    /// The listed column `column`.
    pub(crate) fn field(&self, column: &str) -> Option<&Field> {
        self.schema
            .fields()
            .iter()
            .find(|field| field.name() == column)
            .map(|field| field.as_ref())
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
            "semantic view \"{}\" answers only SUM, MIN or MAX of its metrics, grouped by its dimensions; \
             it has no rows to read",
            self.name
        )))
    }
}
