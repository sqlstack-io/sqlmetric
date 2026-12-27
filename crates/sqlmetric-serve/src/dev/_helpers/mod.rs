//! The helpers behind `sqlmetric dev` and `sqlmetric serve`: what Postgres and MCP clients reach first, the semantic views they read and the warehouse that answers their metric queries.

pub(crate) mod connected;
pub(crate) mod mcp;
pub(crate) mod postgres;
pub(crate) mod pushdown;
pub(crate) mod views;
