//! Why the local server cannot start.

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
    /// A query dev swaps for another did not tokenize.
    #[error("cannot read the catalog queries dev swaps: {0}")]
    SwappedQuery(String),
    /// The address could not be bound or the server stopped.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
