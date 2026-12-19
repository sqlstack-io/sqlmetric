//! The cases the expression tests run.

/// An SQL expression and the names it reads, or none when it is not SQL.
pub(crate) struct ReferenceTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_names: Option<Vec<&'static str>>,
}
