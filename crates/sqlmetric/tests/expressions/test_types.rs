//! The cases the expression tests run.

/// A caller's filter and the refusal it gets, or none when it is allowed.
pub(crate) struct QueryFilterTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_refusal: Option<String>,
}

/// An SQL expression and the names it reads, or none when it is not SQL.
pub(crate) struct ReferenceTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_names: Option<Vec<&'static str>>,
}

/// SQL a cache might keep the answer of, and whether it reads something other than its data.
pub(crate) struct ReadsVolatileTestCase {
    pub description: &'static str,
    pub sql: &'static str,
    pub expected_volatile: bool,
}
