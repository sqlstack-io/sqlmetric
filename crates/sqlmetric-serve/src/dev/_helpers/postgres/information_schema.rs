//! `PostgresInformationSchema`: `information_schema` as PostgreSQL 17 answers it, from the recorded views, naming the database clients connect to and listing each semantic view in `tables` and `columns`, as the engine answers it; DataFusion's own for the tables PostgreSQL has none of.

use std::sync::Arc;

use async_trait::async_trait;
use datafusion::catalog::information_schema::InformationSchemaProvider;
use datafusion::catalog::{CatalogProvider, SchemaProvider, TableProvider};
use datafusion::error::DataFusionError;
use datafusion::execution::context::SessionContext;

use crate::dev::_helpers::postgres::catalog_arrays::PgCatalogWithArrays;
use crate::dev::_helpers::postgres::pg_catalog::{CatalogRelation, PgCatalog};
use crate::dev::constants::{INFORMATION_SCHEMA, INFORMATION_SCHEMA_PREFIX, PG_CATALOG, SCHEMA};
use crate::dev::models::RecordedRelation;

/// The recorded views of `information_schema` in `catalog`, and DataFusion's `information_schema` tables PostgreSQL records none of the same name for.
#[derive(Debug)]
pub(crate) struct PostgresInformationSchema {
    tables: InformationSchemaProvider,
    catalog: PgCatalog,
}

impl PostgresInformationSchema {
    /// The schema for `session`, reading its recorded views from `catalog`.
    pub(crate) fn new(session: &SessionContext, catalog: PgCatalog) -> Self {
        let tables: InformationSchemaProvider =
            InformationSchemaProvider::new(Arc::clone(session.state().catalog_list()));
        Self { tables, catalog }
    }

    /// The recorded view named `name`, in any case, under its recorded name.
    fn recorded(&self, name: &str) -> Option<(String, &RecordedRelation)> {
        let recorded: String = format!("{INFORMATION_SCHEMA_PREFIX}{}", name.to_ascii_lowercase());
        let relation: &RecordedRelation = self.catalog.recorded.get(&recorded)?;
        Some((recorded, relation))
    }
}

#[async_trait]
impl SchemaProvider for PostgresInformationSchema {
    fn table_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .catalog
            .recorded
            .keys()
            .filter_map(|name: &String| name.strip_prefix(INFORMATION_SCHEMA_PREFIX))
            .map(str::to_owned)
            .collect();
        for name in self.tables.table_names() {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        names
    }

    async fn table(&self, name: &str) -> Result<Option<Arc<dyn TableProvider>>, DataFusionError> {
        if let Some((recorded, relation)) = self.recorded(name) {
            return Ok(Some(Arc::new(CatalogRelation {
                schema: relation.batch.schema(),
                catalog: self.catalog.clone(),
                name: recorded,
            })));
        }
        self.tables.table(name).await
    }

    fn table_exist(&self, name: &str) -> bool {
        self.recorded(name).is_some() || self.tables.table_exist(name)
    }
}

/// `public`, whose tables a query names without a schema, with `pg_catalog`'s as well, as PostgreSQL's search path finds them, so `SELECT * FROM pg_locks` reads `pg_catalog.pg_locks`. Only `public`'s own tables are listed, and tables registered in it are registered in `public`.
#[derive(Debug)]
pub(crate) struct SearchPath {
    pub(crate) public: Arc<dyn SchemaProvider>,
    pub(crate) pg_catalog: Arc<dyn SchemaProvider>,
}

#[async_trait]
impl SchemaProvider for SearchPath {
    fn table_names(&self) -> Vec<String> {
        self.public.table_names()
    }

    async fn table(&self, name: &str) -> Result<Option<Arc<dyn TableProvider>>, DataFusionError> {
        match self.public.table(name).await? {
            Some(table) => Ok(Some(table)),
            None => self.pg_catalog.table(name).await,
        }
    }

    fn table_exist(&self, name: &str) -> bool {
        self.public.table_exist(name) || self.pg_catalog.table_exist(name)
    }

    fn register_table(
        &self,
        name: String,
        table: Arc<dyn TableProvider>,
    ) -> Result<Option<Arc<dyn TableProvider>>, DataFusionError> {
        self.public.register_table(name, table)
    }

    fn deregister_table(
        &self,
        name: &str,
    ) -> Result<Option<Arc<dyn TableProvider>>, DataFusionError> {
        self.public.deregister_table(name)
    }
}

/// The database's catalog, answering `information_schema` with `information_schema` but leaving it out of the schemas it lists, as DataFusion's own does, so the drivers reading the schemas list the same ones as before, and answering `public` through the search path.
#[derive(Debug)]
pub(crate) struct WithInformationSchema {
    pub(crate) catalog: Arc<dyn CatalogProvider>,
    pub(crate) information_schema: Arc<dyn SchemaProvider>,
}

impl CatalogProvider for WithInformationSchema {
    fn schema_names(&self) -> Vec<String> {
        self.catalog.schema_names()
    }

    fn schema(&self, name: &str) -> Option<Arc<dyn SchemaProvider>> {
        if name.eq_ignore_ascii_case(INFORMATION_SCHEMA) {
            return Some(Arc::clone(&self.information_schema));
        }
        let pg_catalog = || -> Option<Arc<dyn SchemaProvider>> {
            let catalog: Arc<dyn SchemaProvider> = self.catalog.schema(PG_CATALOG)?;
            Some(Arc::new(PgCatalogWithArrays { catalog }))
        };
        if name.eq_ignore_ascii_case(PG_CATALOG) {
            return pg_catalog();
        }
        if name.eq_ignore_ascii_case(SCHEMA) {
            return Some(Arc::new(SearchPath {
                public: self.catalog.schema(name)?,
                pg_catalog: pg_catalog()?,
            }));
        }
        self.catalog.schema(name)
    }

    fn register_schema(
        &self,
        name: &str,
        schema: Arc<dyn SchemaProvider>,
    ) -> Result<Option<Arc<dyn SchemaProvider>>, DataFusionError> {
        self.catalog.register_schema(name, schema)
    }

    fn deregister_schema(
        &self,
        name: &str,
        cascade: bool,
    ) -> Result<Option<Arc<dyn SchemaProvider>>, DataFusionError> {
        self.catalog.deregister_schema(name, cascade)
    }
}
