//! `sqlmetric --manifest`: commands on a MetricFlow semantic_manifest.json.

use crate::helpers::{mismatched, sqlmetric_in_tests};
use crate::test_types::ManifestRunTestCase;

const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_partial_dbt_columns_when_reading_a_target_then_missing_columns_are_resolved() {
    let test_cases = [
        ManifestRunTestCase {
            description: "query validates after resolving missing columns",
            arguments: &["query", "--format=csv"],
            expected_code: 0,
            expected_first_line: "revenue",
            expected_stderr: vec![],
        },
        ManifestRunTestCase {
            description: "compile resolves the same partial model",
            arguments: &["compile", "--dialect=snowflake"],
            expected_code: 0,
            expected_first_line: "WITH",
            expected_stderr: vec![],
        },
    ];
    let warehouse = crate::helpers::shop_warehouse();
    let dir = warehouse.path();
    let manifest = dir.join("semantic_manifest.json");
    std::fs::copy(
        crate::helpers::shop_root().join("../shop_metricflow/semantic_manifest.json"),
        &manifest,
    )
    .expect("copy manifest");
    std::fs::write(dir.join("manifest.json"), r#"{"nodes":{"orders":{"database":"shop","schema":"main_marts","alias":"fct_orders","columns":{"ordered_at":{"data_type":"TIMESTAMP"}}}}}"#).expect("write partial declarations");
    let target = dir.join("shop.duckdb");
    for test_case in test_cases {
        let mut args = test_case.arguments.to_vec();
        args.extend([
            "--manifest",
            manifest.to_str().expect("manifest"),
            "--target",
            target.to_str().expect("target"),
            "--metrics",
            "revenue",
        ]);
        let (code, output, error) = sqlmetric_in_tests(&args);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {error}",
            test_case.description
        );
        assert!(
            output.starts_with(test_case.expected_first_line),
            "{}: {output}",
            test_case.description
        );
    }
}

#[test]
fn given_a_metricflow_manifest_when_running_commands_then_they_read_it() {
    let test_cases = [
        ManifestRunTestCase {
            description: "compile summarises the manifest, its conversion metrics included",
            arguments: &["--manifest", SHOP, "compile"],
            expected_code: 0,
            expected_first_line: "Compiled 11 semantic models, 73 metrics and 3 views: 0 errors and 0 warnings.",
            expected_stderr: Vec::new(),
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
