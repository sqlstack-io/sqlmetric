//! `read_sqlbuild`: SQLBuild's compiled semantics read from memory, with no file at the path it names.

use std::path::{Path, PathBuf};

use crate::test_types::ReadTestCase;

#[test]
fn given_sqlbuilds_semantics_in_memory_when_reading_then_they_read_as_the_file_would() {
    let test_cases = [
        ReadTestCase {
            description: "every model header, metric file and view is read",
            fixture: "semantic.json",
            path: "target/semantic.json",
            expected_counts: Some((4, 9, 1)),
            expected_error: None,
        },
        ReadTestCase {
            description: "a refusal names the path the caller gives",
            fixture: "future_version.json",
            path: "target/semantic.json",
            expected_counts: None,
            expected_error: Some(
                "target/semantic.json: semantic_version 2 is not one this release reads; \
                 it reads 1, so upgrade sqlmetric or compile with a matching SQLBuild",
            ),
        },
    ];
    let root: PathBuf =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/sqlbuild_semantic_layer");
    for test_case in test_cases {
        let text: String =
            std::fs::read_to_string(root.join(test_case.fixture)).expect("read the fixture");
        let read = sqlmetric::read_sqlbuild(&text, Path::new(test_case.path));
        let counts: Option<(usize, usize, usize)> = read.as_ref().ok().map(|loaded| {
            (
                loaded.project.semantic_models.len(),
                loaded.project.metrics.len(),
                loaded.project.views.len(),
            )
        });
        let error: Option<String> = read.err().map(|error| error.to_string());
        assert_eq!(
            counts, test_case.expected_counts,
            "{}",
            test_case.description
        );
        assert_eq!(
            error.as_deref(),
            test_case.expected_error,
            "{}",
            test_case.description
        );
    }
}
