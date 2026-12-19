//! The cases the CLI tests run.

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

/// A run whose exit code, stdout and stderr are known exactly.
pub(crate) struct ExactRunTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout: &'static str,
    pub expected_stderr: &'static str,
}

/// A `compile --json` run and the report's verdict, diagnostic codes and files.
pub(crate) struct JsonReportTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub expected_code: i32,
    pub expected_ok: bool,
    pub expected_codes: Vec<&'static str>,
    pub expected_files: Vec<&'static str>,
}

/// A run whose stdout and stderr must contain, and must not contain, some texts.
pub(crate) struct FragmentRunTestCase {
    pub description: &'static str,
    pub source: ProjectSource,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_stdout_prefix: &'static str,
    pub expected_stdout_suffix: &'static str,
    pub expected_present: Vec<&'static str>,
    pub expected_absent: Vec<&'static str>,
}

/// A `schema <metric> --json` run and the metric's kind, inputs and models.
pub(crate) struct MetricJsonTestCase {
    pub description: &'static str,
    pub metric: &'static str,
    pub expected_kind: &'static str,
    pub expected_inputs: Vec<&'static str>,
    pub expected_models: Vec<&'static str>,
}

/// A run from the repository's `tests` directory, with its exit code, first stdout line and stderr fragments.
pub(crate) struct ManifestRunTestCase {
    pub description: &'static str,
    pub arguments: &'static [&'static str],
    pub expected_code: i32,
    pub expected_first_line: &'static str,
    pub expected_stderr: Vec<&'static str>,
}
