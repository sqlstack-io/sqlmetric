//! Exit codes.

/// The project has errors.
pub(crate) const PROJECT_INVALID: u8 = 1;

/// The project could not be read at all.
pub(crate) const LOAD_FAILURE: u8 = 2;

/// A name names nothing in the project.
pub(crate) const NOT_FOUND: u8 = 3;

/// The metric query cannot be planned.
pub(crate) const QUERY_INVALID: u8 = 4;

/// The warehouse could not answer the planned query.
pub(crate) const EXECUTION_FAILURE: u8 = 5;

/// The command line is not a valid `sqlmetric` command.
pub(crate) const USAGE_ERROR: u8 = 64;

/// The environment variable holding the service-account key `sqlmetric serve --sqb-server` signs in with.
pub(crate) const SQB_KEY_VARIABLE: &str = "SQLMETRIC_SQB_KEY";

/// What `sqlmetric serve` says when it is not given `--http`, its only listener, before clap's own list of missing arguments.
pub(crate) const SERVE_NEEDS_HTTP: &str = "sqlmetric serve answers MCP clients only at --http ADDRESS:PORT, such as --http 127.0.0.1:8080 (or --http 0.0.0.0:8443 with --tls-cert and --tls-key for other machines); pass it";
