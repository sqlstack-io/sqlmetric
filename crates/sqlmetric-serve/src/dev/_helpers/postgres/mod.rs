//! What Postgres clients reach first: the query log, the statement guard, the settings drivers read, the functions drivers call and the rules that plan their catalog queries.

pub(crate) mod catalog_arrays;
pub(crate) mod functions;
pub(crate) mod information_schema;
pub(crate) mod planners;
pub(crate) mod query_log;
pub(crate) mod regproc_rule;
pub(crate) mod set_returning_rule;
pub(crate) mod settings;
pub(crate) mod signatures;
pub(crate) mod statement_guard;
pub(crate) mod statement_timeout;
pub(crate) mod subquery_rule;
