//! What Postgres clients reach first: the handlers that answer them, the query log, the statement guard, the settings, cursors and transactions, the functions drivers call, those BI tools write that answer as PostgreSQL's, and the rules that plan their catalog queries and casts.

pub(crate) mod catalog_arrays;
pub(crate) mod catalog_functions;
pub(crate) mod cursors;
pub(crate) mod date_functions;
pub(crate) mod functions;
pub(crate) mod handlers;
pub(crate) mod hooks;
pub(crate) mod information_schema;
pub(crate) mod integer_cast_rule;
pub(crate) mod kept_subqueries;
pub(crate) mod letter_case;
pub(crate) mod parameters;
pub(crate) mod pg_catalog;
pub(crate) mod planners;
pub(crate) mod query_log;
pub(crate) mod recorded_catalog;
pub(crate) mod regproc_casts;
pub(crate) mod set_returning_rule;
pub(crate) mod settings;
pub(crate) mod sign;
pub(crate) mod signatures;
pub(crate) mod statement_guard;
pub(crate) mod subquery_rule;
pub(crate) mod to_char;
pub(crate) mod transactions;
pub(crate) mod wire_text;
