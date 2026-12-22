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
    DATABASE, INFORMATION_SCHEMA, PG_CATALOG, POSTGRES_INFORMATION_SCHEMA_VIEWS, SCHEMA,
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
