//! The catalog a caller signed in by access token reads, built for its context the first time a caller with it signs in.

use sqlmetric::context::types::QueryContext;

use crate::dev::_helpers::views::caller_catalog::caller_catalog;
use crate::dev::models::ContextCatalogs;
use crate::dev::models::ViewCatalog;

impl ContextCatalogs {
    /// The catalog a caller with `context` reads: the one built for it before, else one built now, typing each view through a read-only connection to the target that is closed once it is built, so the server holds no lock on the target between sign-ins. Blocks while it builds; fails when the target cannot be opened.
    pub(crate) fn catalog(&self, context: &QueryContext) -> Result<ViewCatalog, String> {
        let mut built = self
            .built
            .lock()
            .map_err(|_| "the catalogs of signed-in callers are unusable".to_owned())?;
        if let Some((_, catalog)) = built.iter().find(|(known, _)| known == context) {
            return Ok(catalog.clone());
        }
        let config = duckdb::Config::default()
            .access_mode(duckdb::AccessMode::ReadOnly)
            .map_err(|error| error.to_string())?;
        let connection = duckdb::Connection::open_with_flags(&self.target, config)
            .map_err(|error| format!("cannot open {}: {error}", self.target.display()))?;
        let (catalog, _, _) = caller_catalog(&self.project, &connection, context, &self.warehouse);
        built.push((context.clone(), catalog.clone()));
        Ok(catalog)
    }
}
