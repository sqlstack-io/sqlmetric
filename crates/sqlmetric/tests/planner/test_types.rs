//! The cases the planner tests run.

use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::OrderKey;
use sqlmetric::planner::models::MetricQuery;

/// Source names that cannot safely share a catalog key.
pub(crate) struct SourceKeyTestCase {
    pub description: &'static str,
    pub names: &'static [&'static str],
    pub expected_reason: &'static str,
}

/// A physical schema supplied separately from the quoted logical name.
pub(crate) struct PhysicalTestCase {
    pub description: &'static str,
    pub schema: Option<&'static str>,
    pub expected_path: Option<[&'static str; 2]>,
}

/// A query and either the columns its plan returns or the codes of the errors that stop it.
pub(crate) struct PlanTestCase {
    pub description: &'static str,
    pub query: MetricQuery,
    pub expected_outcome: Result<Vec<&'static str>, Vec<DiagnosticCode>>,
}

/// A day spine type supplied by an embedder and the expected planner refusal, if any.
pub(crate) struct SpineTestCase {
    pub description: &'static str,
    pub data_type: &'static str,
    pub expected_error: Option<DiagnosticCode>,
}

/// A query supported by every DuckDB conversion target.
pub(crate) struct DialectTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_missing: Vec<&'static str>,
}

/// A query of a whole saved query that sets some of its order and limit, and how the planned SQL ends.
pub(crate) struct SavedOrderTestCase {
    pub description: &'static str,
    pub order_by: Vec<OrderKey>,
    pub limit: Option<u64>,
    pub expected_ending: &'static str,
}
