//! What Postgres clients reach first: the query log, the statement guard, the functions drivers call and the rule that plans their catalog subqueries.

pub(crate) mod functions;
pub(crate) mod query_log;
pub(crate) mod statement_guard;
pub(crate) mod subquery_rule;
