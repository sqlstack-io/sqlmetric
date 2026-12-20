//! Why the local server cannot start.

/// Why the local server cannot start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The project has no semantic view to list.
    #[error(
        "the project has no semantic view that can be served; sqlmetric dev lists only semantic views"
    )]
    NoViews,
    /// DataFusion refused the catalog.
    #[error("cannot build the catalog: {0}")]
    Catalog(String),
    /// The address could not be bound or the server stopped.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
