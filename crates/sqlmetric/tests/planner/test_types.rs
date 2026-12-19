//! The cases the planner tests run.

use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::planner::models::MetricQuery;

/// A query and either the columns its plan returns or the codes of the errors that stop it.
pub(crate) struct PlanTestCase {
    pub description: &'static str,
    pub query: MetricQuery,
    pub expected_outcome: Result<Vec<&'static str>, Vec<DiagnosticCode>>,
}
