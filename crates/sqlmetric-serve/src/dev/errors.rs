//! Why the local server cannot start, and the PostgreSQL errors it answers a statement with.

/// Why the local server cannot start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The project has no semantic view to list; `omitted` names each view left out, and why.
    #[error(
        "the project has no semantic view that can be served; sqlmetric dev lists only semantic views"
    )]
    NoViews {
        /// Each view or column left out, and why.
        omitted: Vec<String>,
    },
    /// DataFusion refused the catalog.
    #[error("cannot build the catalog: {0}")]
    Catalog(String),
    /// The address could not be bound or the server stopped.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// An error PostgreSQL reports with its own SQLSTATE, raised while dev plans or runs a statement, such as a division by zero.
#[derive(Debug, thiserror::Error)]
#[error("{message}")]
pub(crate) struct PostgresError {
    /// The SQLSTATE, such as `22012`.
    pub(crate) code: &'static str,
    /// PostgreSQL's message, or dev's where PostgreSQL would answer.
    pub(crate) message: String,
}
