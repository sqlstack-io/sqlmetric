//! `PostgresInformationSchema`: DataFusion's `information_schema`, with `columns` shaped as PostgreSQL's, which Npgsql reads `udt_name` and the character set columns from, and PostgreSQL's constraint views, which Power BI reads keys from.

use std::collections::BTreeMap;
use std::sync::Arc;

use async_trait::async_trait;
use datafusion::catalog::information_schema::InformationSchemaProvider;
use datafusion::catalog::{CatalogProvider, SchemaProvider, TableProvider};
use datafusion::datasource::ViewTable;
use datafusion::error::DataFusionError;
use datafusion::execution::context::SessionContext;
use datafusion::logical_expr::LogicalPlan;

use crate::dev::_helpers::postgres::catalog_arrays::PgCatalogWithArrays;
use crate::dev::constants::{
    DATABASE, INFORMATION_SCHEMA, PG_CATALOG, POSTGRES_INFORMATION_SCHEMA_VIEWS,
};

/// DataFusion's `information_schema` tables, except those in `POSTGRES_INFORMATION_SCHEMA_VIEWS`, each PostgreSQL's view of the same name over `pg_catalog`.
#[derive(Debug)]
pub(crate) struct PostgresInformationSchema {
    tables: InformationSchemaProvider,
    views: BTreeMap<&'static str, Arc<ViewTable>>,
}

impl PostgresInformationSchema {
    /// The schema for `session`, whose `pg_catalog` must be set up, since `columns` reads it.
    pub(crate) fn new(session: &SessionContext) -> Result<Self, DataFusionError> {
        let mut views: BTreeMap<&'static str, Arc<ViewTable>> = BTreeMap::new();
        for (name, definition) in POSTGRES_INFORMATION_SCHEMA_VIEWS {
            let sql: String = definition.replace("{database}", DATABASE);
            let plan: LogicalPlan =
                futures::executor::block_on(session.state().create_logical_plan(&sql))?;
            views.insert(name, Arc::new(ViewTable::new(plan, Some(sql))));
        }
        Ok(Self {
            tables: InformationSchemaProvider::new(Arc::clone(session.state().catalog_list())),
            views,
        })
    }

    /// The PostgreSQL view named `name`, in any case.
    fn view(&self, name: &str) -> Option<&Arc<ViewTable>> {
        self.views
            .iter()
            .find(|(view, _)| view.eq_ignore_ascii_case(name))
            .map(|(_, table)| table)
    }
}

#[async_trait]
impl SchemaProvider for PostgresInformationSchema {
    fn table_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self.tables.table_names();
        for view in self.views.keys() {
            if !names.iter().any(|name: &String| name == view) {
                names.push((*view).to_string());
            }
        }
        names
    }

    async fn table(&self, name: &str) -> Result<Option<Arc<dyn TableProvider>>, DataFusionError> {
        if let Some(view) = self.view(name) {
            return Ok(Some(Arc::clone(view) as Arc<dyn TableProvider>));
        }
        self.tables.table(name).await
    }

    fn table_exist(&self, name: &str) -> bool {
        self.view(name).is_some() || self.tables.table_exist(name)
    }
}

/// The database's catalog, answering `information_schema` with `information_schema` but leaving it out of the schemas it lists, as DataFusion's own does, so `pg_namespace`, `pg_class` and the drivers reading them list the same schemas and tables as before.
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
        if name.eq_ignore_ascii_case(PG_CATALOG) {
            let catalog: Arc<dyn SchemaProvider> = self.catalog.schema(name)?;
            return Some(Arc::new(PgCatalogWithArrays { catalog }));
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
