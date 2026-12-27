//! SQLMetric's semantic views over the Postgres wire protocol, for BI tools and SQL clients, and over MCP, for AI agents.

#![forbid(unsafe_code)]

pub mod cache;
pub mod dev;

pub use crate::dev::main::dev_session::dev_session;
pub use crate::dev::main::fetch_semantics::fetch_semantics;
pub use crate::dev::main::listening::listening;
pub use crate::dev::main::read_oauth::read_oauth;
pub use crate::dev::main::read_tokens::read_tokens;
pub use crate::dev::main::semantic_source::semantic_source;
pub use crate::dev::main::serve_dev::serve_dev;
pub use crate::dev::main::serve_session::serve_session;
pub use crate::dev::main::serve_signed_in::serve_signed_in;
pub use crate::dev::main::tls_identity::tls_identity;
