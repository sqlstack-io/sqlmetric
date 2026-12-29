//! `to_dialect`: a planned query written for another warehouse.

use crate::diagnostics::models::Diagnostic;
use crate::planner::main::translate::translate;
use crate::planner::models::{DialectSql, PlannedQuery};
use crate::planner::types::{Dialect, Planning};

/// Translate a query using the column types and relation names declared by its models.
pub fn to_dialect(planned: &PlannedQuery, dialect: Dialect) -> Result<DialectSql, Diagnostic> {
    translate(planned, dialect, Planning::from(dialect))
}
