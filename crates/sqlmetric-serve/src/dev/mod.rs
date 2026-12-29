//! `sqlmetric dev` and `sqlmetric serve`: servers that answer MCP clients over the semantic views, dev on 127.0.0.1 without signing anyone in and serve to clients that sign in with a token.

pub(crate) mod _helpers;
pub mod constants;
pub mod errors;
pub mod main;
pub mod models;
pub mod types;
