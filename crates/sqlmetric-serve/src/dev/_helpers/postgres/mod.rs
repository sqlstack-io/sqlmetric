//! What Postgres clients reach first: signing in by token, the handlers that answer them through the engine, the query log, the settings, cursors and transactions, the catalog functions the engine calls, and the rows dev adds to the recorded catalog.

pub(crate) mod catalog_functions;
pub(crate) mod cursors;
pub(crate) mod engine;
pub(crate) mod engine_functions;
pub(crate) mod engine_objects;
pub(crate) mod function_signatures;
pub(crate) mod handlers;
pub(crate) mod hooks;
pub(crate) mod information_schema_rows;
pub(crate) mod pg_catalog;
pub(crate) mod query_log;
pub(crate) mod recorded_catalog;
pub(crate) mod ring_provider;
pub(crate) mod server;
pub(crate) mod setting_frames;
pub(crate) mod settings;
pub(crate) mod sign_in;
pub(crate) mod signatures;
pub(crate) mod tokens;
pub(crate) mod transactions;
pub(crate) mod wire_text;
