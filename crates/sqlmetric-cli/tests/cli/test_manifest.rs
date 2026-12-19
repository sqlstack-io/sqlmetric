//! `sqlmetric --manifest`: commands on a MetricFlow semantic_manifest.json.

use crate::helpers::{mismatched, sqlmetric_in_tests};
use crate::test_types::ManifestRunTestCase;

const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_a_metricflow_manifest_when_running_commands_then_they_read_it() {
    let test_cases = [
        ManifestRunTestCase {
            description: "compile summarises the manifest and warns about what it leaves out",
            arguments: &["--manifest", SHOP, "compile"],
            expected_code: 0,
            expected_first_line: "Compiled 10 semantic models, 48 metrics and 3 views: 0 errors and 4 warnings.",
            expected_stderr: vec![
                "warning[SM012]: metric \"session_to_order_conversion\" is left out: conversion metrics are not supported yet",
                "--> semantic_manifest.json (metric.session_to_order_conversion)",
            ],
        },
        ManifestRunTestCase {
            description: "schema shows a saved query as a view",
            arguments: &["--manifest", SHOP, "schema", "sales"],
            expected_code: 0,
            expected_first_line: "View sales  Order revenue by channel, region and plan",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a manifest and a project directory together are a usage error",
            arguments: &[
                "--manifest",
                SHOP,
                "--project-dir",
                "projects/shop",
                "compile",
            ],
            expected_code: 64,
            expected_first_line: "",
            expected_stderr: vec!["cannot be used with"],
        },
        ManifestRunTestCase {
            description: "a missing manifest cannot be read",
            arguments: &["--manifest", "projects/nothing_here.json", "compile"],
            expected_code: 2,
            expected_first_line: "",
            expected_stderr: vec!["error: cannot read projects/nothing_here.json"],
        },
    ];
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(test_case.arguments);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(
            stdout.lines().next().unwrap_or_default(),
            test_case.expected_first_line,
            "{}",
            test_case.description
        );
        assert_eq!(
            mismatched(&stderr, &test_case.expected_stderr, true),
            Vec::<String>::new(),
            "{}: {stderr}",
            test_case.description
        );
    }
}
