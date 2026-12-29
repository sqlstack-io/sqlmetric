//! The helpers behind `sqlmetric dev` and `sqlmetric serve`: the MCP surface callers reach, signing them in, the semantic views they read and the warehouse that answers their queries.

pub(crate) mod connected;
pub(crate) mod mcp;
pub(crate) mod pushdown;
pub(crate) mod signing;
pub(crate) mod views;
