//! The catalog a caller signed in by access token reads, built for its context the first time a caller with it signs in.

use sqlmetric::context::types::QueryContext;

use crate::dev::_helpers::views::caller_catalog::caller_catalog;
use crate::dev::constants::MAX_CONTEXT_CATALOGS;
use crate::dev::models::ContextCatalogs;
use crate::dev::models::ViewCatalog;

impl ContextCatalogs {
    /// The catalog a caller with `context` reads: the one built for it before, else one built now, typing each view through a read-only connection to the target that is closed once it is built, so the server holds no lock on the target between sign-ins. Blocks while it builds, one build at a time, holding the catalogs only to look one up and to keep it, of which `MAX_CONTEXT_CATALOGS` are kept, the one built longest ago dropped first. Fails, saying nothing of the target, when it cannot be opened.
    pub(crate) fn catalog(&self, context: &QueryContext) -> Result<ViewCatalog, String> {
        let unusable = || "the catalogs of signed-in callers are unusable".to_owned();
        if let Some(catalog) = self.built_for(context).map_err(|_| unusable())? {
            return Ok(catalog);
        }
        let _building = self.building.lock().map_err(|_| unusable())?;
        if let Some(catalog) = self.built_for(context).map_err(|_| unusable())? {
            return Ok(catalog);
        }
        let unreadable = |_| "the views of the caller's context cannot be read".to_owned();
        let config = duckdb::Config::default()
            .access_mode(duckdb::AccessMode::ReadOnly)
            .map_err(unreadable)?;
        let connection =
            duckdb::Connection::open_with_flags(&self.target, config).map_err(unreadable)?;
        let (catalog, _, _) = caller_catalog(&self.project, &connection, context, &self.warehouse);
        let mut built = self.built.lock().map_err(|_| unusable())?;
        if built.len() == MAX_CONTEXT_CATALOGS {
            built.remove(0);
        }
        built.push((context.clone(), catalog.clone()));
        Ok(catalog)
    }

    /// The catalog built before for `context`, none when none was; fails when another thread panicked holding the catalogs.
    fn built_for(&self, context: &QueryContext) -> Result<Option<ViewCatalog>, ()> {
        let built = self.built.lock().map_err(|_| ())?;
        Ok(built
            .iter()
            .find(|(known, _)| known == context)
            .map(|(_, catalog)| catalog.clone()))
    }
}
