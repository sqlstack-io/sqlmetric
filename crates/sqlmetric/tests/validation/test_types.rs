//! The cases the validation tests run.

use sqlmetric::diagnostics::types::DiagnosticCode;

/// The shop project with one text replaced once in one file.
pub(crate) struct ShopEdit {
    pub file: &'static str,
    pub from: &'static str,
    pub to: &'static str,
}

/// A copy of the shop project with some edits applied and some files removed.
#[derive(Default)]
pub(crate) struct ProjectSource {
    pub edits: Vec<ShopEdit>,
    pub removed: Vec<&'static str>,
}

/// One way to break the shop project, and the diagnostics it must report, each with a message fragment.
pub(crate) struct BreakTestCase {
    pub description: &'static str,
    pub edit: ShopEdit,
    pub expected_diagnostics: &'static [(DiagnosticCode, &'static str)],
}

/// A project that does not load, and a fragment of the error that stops it.
pub(crate) struct LoadFailureTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub expected_error: &'static str,
}

/// A project that loads, with its counts and its diagnostics.
pub(crate) struct CleanProjectTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub expected_counts: (usize, usize, usize),
    pub expected_diagnostics: usize,
}
