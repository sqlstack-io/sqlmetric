//! Why `sqlmetric dev` or `sqlmetric serve` cannot start.

/// Why the server cannot start.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    /// The project has no semantic view to list; `omitted` names each view left out, and why.
    #[error(
        "the project has no semantic view that can be served; sqlmetric dev answers only over semantic views"
    )]
    NoViews {
        /// Each view or column left out, and why.
        omitted: Vec<String>,
    },
    /// The tokens file cannot be read, or does not name each caller as `read_tokens` reads them; `reason` never quotes the file, which holds token hashes.
    #[error("cannot use the tokens file {path}: {reason}")]
    Tokens {
        /// The tokens file.
        path: String,
        /// Why, such as the line of a TOML syntax error.
        reason: String,
    },
    /// The TLS certificate chain or private key cannot be read or do not form a server identity.
    #[error("cannot use the TLS certificate and key: {0}")]
    Tls(String),
    /// The address is not a loopback address and no TLS certificate was given, so tokens would cross the network in clear.
    #[error(
        "refusing to listen on {0}, which is not a loopback address, without TLS: give a certificate and key"
    )]
    Unencrypted(std::net::SocketAddr),
    /// No caller of the tokens file reads any semantic view; `omitted` names each view left out for each caller, and why.
    #[error("no caller of the tokens file reads a semantic view that can be served")]
    NoCallerViews {
        /// Each view or column left out, and why, by caller.
        omitted: Vec<String>,
    },
    /// The project could not be read from the SQLBuild server at `url`.
    #[error("cannot read the project from {url}: {reason}")]
    Semantics {
        /// The route read, which names no key.
        url: String,
        /// Why, such as the status the server answered.
        reason: String,
    },
    /// The address could not be bound or the server stopped.
    #[error("{0}")]
    Io(#[from] std::io::Error),
}
