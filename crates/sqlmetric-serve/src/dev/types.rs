//! The types dev names apart from its models.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The connection's settings as `current_setting` reads them for one statement: those as it is bound, which dev replaces with those as its rows run before each `Execute` of a prepared statement, so a `SET` between runs applies.
pub(crate) type SettingsSlot = Arc<Mutex<Arc<HashMap<String, String>>>>;

/// The views one caller reads, with the names of those listed and each view or column left out and why.
pub(crate) type CallerViews = (crate::dev::models::ViewCatalog, Vec<String>, Vec<String>);

/// The generation clients sign in to now, replaced whole when the project changes.
pub(crate) type Served = Arc<std::sync::RwLock<Arc<crate::dev::models::Generation>>>;

/// How a connected server types a project's columns, through a read-only connection to the target.
pub type Retype = Box<
    dyn Fn(
            &sqlmetric::ir::models::SemanticProject,
            &duckdb::Connection,
        ) -> sqlmetric::ir::models::SemanticProject
        + Send
        + Sync,
>;
