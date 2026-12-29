//! The types dev names apart from its models.

use std::sync::Arc;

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
