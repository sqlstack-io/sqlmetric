//! The cases the join graph tests run.

/// Two shop models and the join paths between them.
pub(crate) struct JoinTestCase {
    pub description: &'static str,
    pub from: &'static str,
    pub to: &'static str,
    pub expected_paths: Vec<&'static str>,
}
