//! `sqlmetric serve`'s HTTP surface: MCP at `/mcp`, whose tools search, describe and query the semantic views a caller reads, signing callers in by bearer token or OAuth access token, and the OAuth protected resource metadata that tells MCP clients where to sign in.

pub(crate) mod access_tokens;
pub(crate) mod catalogs;
pub(crate) mod jsonrpc;
pub(crate) mod listener;
pub(crate) mod routes;
pub(crate) mod tools;
