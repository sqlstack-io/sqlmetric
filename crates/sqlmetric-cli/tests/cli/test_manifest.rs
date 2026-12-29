//! `sqlmetric --manifest`: commands on a MetricFlow semantic_manifest.json.

use crate::helpers::{mismatched, sqlmetric_in_tests};
use crate::test_types::{DuckdbManifestTestCase, ManifestRunTestCase, QuotedSourceTestCase};

const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_quoted_sources_when_matching_target_columns_then_snowflake_keeps_the_manifest_spelling() {
    let test_cases = [
        QuotedSourceTestCase {
            description: "lowercase shop",
            expected_relation: r#""shop"."main_marts"."fct_orders""#,
        },
        QuotedSourceTestCase {
            description: "mixed case schema and table",
            expected_relation: r#""shop"."Main_Marts"."Fct_Orders""#,
        },
    ];
    let warehouse = crate::helpers::shop_warehouse();
    let manifest = warehouse.path().join("semantic_manifest.json");
    let target = warehouse.path().join("shop.duckdb");
    let source = std::fs::read(
        crate::helpers::shop_root().join("../shop_metricflow/semantic_manifest.json"),
    )
    .expect("manifest");
    let mut data: serde_json::Value = serde_json::from_slice(&source).expect("JSON");
    for test_case in test_cases {
        data["semantic_models"][0]["node_relation"]["relation_name"] =
            test_case.expected_relation.into();
        std::fs::write(&manifest, data.to_string()).expect("manifest");
        let (code, output, error) = sqlmetric_in_tests(&[
            "compile",
            "--metrics=revenue",
            "--dialect=snowflake",
            "--manifest",
            manifest.to_str().expect("manifest"),
            "--target",
            target.to_str().expect("target"),
        ]);
        assert_eq!(code, 0, "{}: {error}", test_case.description);
        assert!(
            output.contains(&format!("FROM {} ", test_case.expected_relation)),
            "{}: {output}",
            test_case.description
        );
    }
}

#[test]
fn given_optional_dbt_metadata_when_using_duckdb_then_answers_match_the_standalone_manifest() {
    let warehouse = crate::helpers::shop_warehouse();
    let dir = warehouse.path();
    let manifest = dir.join("semantic_manifest.json");
    std::fs::copy(
        crate::helpers::shop_root().join("../shop_metricflow/semantic_manifest.json"),
        &manifest,
    )
    .expect("manifest");
    std::fs::write(dir.join("catalog.json"), "{broken").expect("corrupt catalog");
    let hints = serde_json::json!({"nodes": {
        "orders":{"database":"shop","schema":"main_marts","alias":"fct_orders","columns":{"ordered_at":{"data_type":"TIMESTAMP"}}},
        "spine":{"database":"shop","schema":"main_marts","alias":"metricflow_time_spine","columns":{"date_day":{"data_type":"VARCHAR"}}}
    }});
    std::fs::write(dir.join("manifest.json"), hints.to_string()).expect("type hints");
    let target = dir.join("shop.duckdb");
    let test_cases = [
        DuckdbManifestTestCase {
            description: "unhinted revenue",
            arguments: &["compile", "--metrics=revenue"],
            expected_code: 0,
        },
        DuckdbManifestTestCase {
            description: "read a spine with an unexpected type",
            arguments: &[
                "compile",
                "--metrics=revenue_last_year",
                "--group-by=metric_time__month",
            ],
            expected_code: 0,
        },
        DuckdbManifestTestCase {
            description: "sales export",
            arguments: &["compile", "--view=sales", "--export"],
            expected_code: 0,
        },
        DuckdbManifestTestCase {
            description: "query requires a target",
            arguments: &["query", "--metrics=revenue"],
            expected_code: 64,
        },
        DuckdbManifestTestCase {
            description: "query the actual spine",
            arguments: &[
                "query",
                "--metrics=revenue_last_year",
                "--group-by=metric_time__month",
                "--format=csv",
                "--target",
                target.to_str().expect("path"),
            ],
            expected_code: 0,
        },
    ];
    for test_case in test_cases {
        let run = |path: &str| {
            let mut args = vec!["--manifest", path];
            args.extend_from_slice(test_case.arguments);
            sqlmetric_in_tests(&args)
        };
        let (code, stdout, stderr) = run(SHOP);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        let (actual, output, error) = run(manifest.to_str().expect("manifest"));
        assert_eq!(
            (actual, output),
            (code, stdout),
            "{}: {error}",
            test_case.description
        );
        assert_eq!(
            error.contains("catalog.json"),
            code == 0,
            "{}: {error}",
            test_case.description
        );
        assert!(
            error.contains(&stderr),
            "{}: {error}",
            test_case.description
        );
    }
}

#[test]
fn given_partial_dbt_columns_when_reading_a_target_then_missing_columns_are_resolved() {
    let test_cases = [
        ManifestRunTestCase {
            description: "query validates after resolving missing columns",
            arguments: &["query", "--format=csv", "--metrics=revenue", "--target"],
            expected_code: 0,
            expected_first_line: "revenue",
            expected_stderr: vec![],
        },
        ManifestRunTestCase {
            description: "compile resolves the same partial model",
            arguments: &[
                "compile",
                "--dialect=snowflake",
                "--metrics=revenue",
                "--target",
            ],
            expected_code: 0,
            expected_first_line: "WITH",
            expected_stderr: vec![],
        },
        ManifestRunTestCase {
            description: "partial hints do not invalidate unrelated DuckDB metrics",
            arguments: &["compile", "--metrics=visitors"],
            expected_code: 0,
            expected_first_line: "WITH",
            expected_stderr: vec![],
        },
        ManifestRunTestCase {
            description: "a warehouse read without a target names the missing column",
            arguments: &["compile", "--dialect=snowflake", "--metrics=revenue"],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["SM004", "orders", "net_amount"],
        },
        ManifestRunTestCase {
            description: "a conversion reads the attributed model's customer key",
            arguments: &[
                "compile",
                "--dialect=snowflake",
                "--metrics=session_to_order_conversion",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["SM004", "orders", "customer_id"],
        },
        ManifestRunTestCase {
            description: "an export opens the requested target read-only",
            arguments: &[
                "compile",
                "--view=sales",
                "--export",
                "--target=missing-target.duckdb",
            ],
            expected_code: 5,
            expected_first_line: "",
            expected_stderr: vec!["cannot open missing-target.duckdb"],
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
        args.extend(
            test_case
                .arguments
                .iter()
                .filter(|arg| **arg == "--target")
                .map(|_| target.to_str().expect("target")),
        );
        args.extend(["--manifest", manifest.to_str().expect("manifest")]);
        let (code, output, error) = sqlmetric_in_tests(&args);
        assert!(
            mismatched(&error, &test_case.expected_stderr, true).is_empty(),
            "{error}"
        );
        assert_eq!(output.is_empty(), test_case.expected_code != 0, "{output}");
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
fn given_partial_dbt_hints_when_joining_then_only_resolved_keys_reach_sql() {
    let test_cases = [
        ManifestRunTestCase {
            description: "a hinted measure needs no other columns",
            arguments: &["--metrics=revenue"],
            expected_code: 0,
            expected_first_line: "WITH",
            expected_stderr: vec![],
        },
        ManifestRunTestCase {
            description: "an unhinted join key is deferred until planning",
            arguments: &[
                "--dialect=snowflake",
                "--metrics=revenue",
                "--group-by=customer__plan_tier",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["SM004", "orders", "custmer_id"],
        },
        ManifestRunTestCase {
            description: "a described model rejects the misspelt key during project validation",
            arguments: &["--metrics=revenue", "--target"],
            expected_code: 1,
            expected_first_line: "",
            expected_stderr: vec!["SM004", "orders", "custmer_id"],
        },
    ];
    let warehouse = crate::helpers::shop_warehouse();
    let dir = warehouse.path();
    let manifest = dir.join("semantic_manifest.json");
    let source = std::fs::read_to_string(
        crate::helpers::shop_root().join("../shop_metricflow/semantic_manifest.json"),
    )
    .expect("manifest");
    let mut data: serde_json::Value = serde_json::from_str(&source).expect("JSON");
    data["semantic_models"][0]["entities"][1]["expr"] = serde_json::json!("custmer_id");
    std::fs::write(&manifest, data.to_string()).expect("write manifest");
    std::fs::write(dir.join("manifest.json"), r#"{"nodes":{"orders":{"database":"shop","schema":"main_marts","alias":"fct_orders","columns":{"net_amount":{"data_type":"DECIMAL(12,2)"},"status":{"data_type":"VARCHAR"}}}}}"#).expect("write hints");
    let target = dir.join("shop.duckdb");
    for test_case in test_cases {
        let mut args = vec![
            "--manifest",
            manifest.to_str().expect("manifest"),
            "compile",
        ];
        args.extend_from_slice(test_case.arguments);
        args.extend(
            test_case
                .arguments
                .iter()
                .filter(|arg| **arg == "--target")
                .map(|_| target.to_str().expect("target")),
        );
        let (code, output, error) = sqlmetric_in_tests(&args);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {error}",
            test_case.description
        );
        assert!(
            mismatched(&error, &test_case.expected_stderr, true).is_empty(),
            "{error}"
        );
        assert_eq!(output.is_empty(), test_case.expected_code != 0, "{output}");
        assert!(
            output.starts_with(test_case.expected_first_line),
            "{output}"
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
