//! The cases the SQLBuild reader tests run.

/// A `semantic.json` fixture read from memory as the file `path`, and what reading it gives.
pub(crate) struct ReadTestCase {
    pub description: &'static str,
    pub fixture: &'static str,
    pub path: &'static str,
    /// The semantic models, metrics and views read, when reading succeeds.
    pub expected_counts: Option<(usize, usize, usize)>,
    /// The error, when reading fails.
    pub expected_error: Option<&'static str>,
}
