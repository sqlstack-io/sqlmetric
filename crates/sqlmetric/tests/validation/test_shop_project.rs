//! The shop project compiles cleanly.

use crate::helpers::{diagnostics, project};
use crate::test_types::{CleanProjectTestCase, ProjectSource};

#[test]
fn given_the_shop_project_when_compiling_then_it_reports_no_diagnostics() {
    let test_cases = [CleanProjectTestCase {
        description: "the shop project as committed",
        source: ProjectSource::default(),
        expected_counts: (11, 39, 5),
        expected_diagnostics: 0,
    }];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let loaded = sqlmetric::load_project(directory.path()).expect("the project loads");
        let counts = (
            loaded.project.semantic_models.len(),
            loaded.project.metrics.len(),
            loaded.project.views.len(),
        );
        assert_eq!(
            counts, test_case.expected_counts,
            "{}",
            test_case.description
        );
        let found = diagnostics(directory.path());
        assert_eq!(
            found.len(),
            test_case.expected_diagnostics,
            "{}: {found:#?}",
            test_case.description
        );
    }
}
