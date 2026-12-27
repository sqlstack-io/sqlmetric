//! A semantic view's columns, as the warehouse types them.

use std::sync::Arc;

use duckdb::arrow::datatypes::{Field, Fields, Schema, SchemaRef};

/// One semantic view's columns. Its rows are never read: the engine answers each aggregate over it with one metric query.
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
