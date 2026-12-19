//! `sqlmetric --manifest` on SQLBuild's compiled `semantic.json`.

use crate::helpers::{
    mismatched, native_shop_warehouse, shop_root, shop_semantic_json, sqlmetric, sqlmetric_in_tests,
};
use crate::test_types::{ManifestRunTestCase, SqlBuildEquivalenceTestCase};

const SEMANTIC_LAYER: &str = "projects/sqlbuild_semantic_layer/semantic.json";

const TARGET: &str = "{target}";

#[test]
fn given_sqlbuilds_semantic_json_when_running_commands_then_they_read_it() {
    let test_cases = [
        ManifestRunTestCase {
            description: "compile reads every model header, metric file and view",
            arguments: &["--manifest", SEMANTIC_LAYER, "compile"],
            expected_code: 0,
            expected_first_line: "Compiled 4 semantic models, 9 metrics and 1 view: 0 errors and 0 warnings.",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a header metric is named bare when only one model declares it",
            arguments: &["--manifest", SEMANTIC_LAYER, "schema", "revenue_per_user"],
            expected_code: 0,
            expected_first_line: "Metric revenue_per_user  Paid revenue for each marketplace user.",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a query names a header metric bare too",
            arguments: &[
                "--manifest",
                SEMANTIC_LAYER,
                "compile",
                "--metrics",
                "total_revenue",
                "--group-by",
                "dim_users__country",
            ],
            expected_code: 0,
            expected_first_line: "WITH b0_rows AS (",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a native project still needs the model's name",
            arguments: &[
                "--project-dir",
                "projects/shop",
                "compile",
                "--metrics",
                "revenue",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["the query names metric \"revenue\", which is not defined"],
        },
        ManifestRunTestCase {
            description: "a bare name two models declare, or another model's metric read from a header, is refused",
            arguments: &[
                "--manifest",
                "projects/sqlbuild_semantic_layer/ambiguous.json",
                "compile",
            ],
            expected_code: 1,
            expected_first_line: "Failed to compile 2 semantic models, 5 metrics and 0 views: 2 errors and 0 warnings.",
            expected_stderr: vec![
                "metric \"fct_payments.refunds_per_payment\" reads \"refund_count\", which is not \
                 among model \"fct_payments\"'s metrics or the project metrics",
                "metric \"rows_per_refund\" reads \"row_count\", which is not among the project \
                 metrics; qualify a model's metric as <model>.<metric>",
            ],
        },
        ManifestRunTestCase {
            description: "a MetricFlow manifest that carries a semantic_version is still MetricFlow's",
            arguments: &[
                "--manifest",
                "projects/sqlbuild_semantic_layer/metricflow_with_version.json",
                "compile",
            ],
            expected_code: 0,
            expected_first_line: "Compiled 0 semantic models, 0 metrics and 0 views: 0 errors and 0 warnings.",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "two foreign keys to one model join it once for each role",
            arguments: &[
                "--manifest",
                SEMANTIC_LAYER,
                "compile",
                "--metrics",
                "total_volume",
                "--group-by",
                "buyer__country",
                "--group-by",
                "seller__country",
            ],
            expected_code: 0,
            expected_first_line: "WITH b0_rows AS (",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a newer semantic_version is refused by name",
            arguments: &[
                "--manifest",
                "projects/sqlbuild_semantic_layer/future_version.json",
                "compile",
            ],
            expected_code: 2,
            expected_first_line: "",
            expected_stderr: vec![
                "semantic_version 2 is not one this release reads; it reads 1, so upgrade sqlmetric \
                 or compile with a matching SQLBuild",
            ],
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

#[test]
fn given_the_shop_project_as_semantic_json_when_running_commands_then_each_answers_as_the_project()
{
    let test_cases = [
        SqlBuildEquivalenceTestCase {
            description: "compile's summary",
            arguments: &["compile"],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "the schema catalog",
            arguments: &["schema"],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "one metric's schema as JSON",
            arguments: &["schema", "orders.revenue_yoy_growth", "--format", "json"],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "revenue and orders by month",
            arguments: &[
                "query",
                "--metrics",
                "orders.revenue,orders.order_count",
                "--group-by",
                "metric_time__month",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "revenue by the shipping and billing countries, two roles of one model",
            arguments: &[
                "query",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "ship_to__country,bill_to__country",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "revenue by the plan a customer had when ordering",
            arguments: &[
                "query",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "customer__plan_tier",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "cumulative and year-over-year revenue through the time spine",
            arguments: &[
                "query",
                "--metrics",
                "orders.revenue_to_date,orders.revenue_yoy_growth",
                "--group-by",
                "metric_time__month",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "units on hand on each month's last day",
            arguments: &[
                "query",
                "--metrics",
                "inventory.units_on_hand",
                "--group-by",
                "metric_time__month",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "exact decimal median and P90 by channel",
            arguments: &[
                "query",
                "--metrics",
                "orders.median_order_value,orders.p90_order_value",
                "--group-by",
                "orders.channel",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "metrics across models by quarter",
            arguments: &[
                "query",
                "--metrics",
                "net_revenue,refund_rate,conversion_rate",
                "--group-by",
                "metric_time__quarter",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "a view with its default filters",
            arguments: &[
                "query", "--view", "finance", "--target", TARGET, "--format", "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "a view's row-level rule reading the caller's region",
            arguments: &[
                "query",
                "--view",
                "regional_sales",
                "--context",
                "region=DACH",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 0,
        },
        SqlBuildEquivalenceTestCase {
            description: "an unknown metric is refused the same way",
            arguments: &[
                "query",
                "--metrics",
                "orders.nothing",
                "--target",
                TARGET,
                "--format",
                "csv",
            ],
            expected_code: 4,
        },
    ];
    let warehouse = native_shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    let compiled = shop_semantic_json();
    let manifest: String = compiled.path().join("semantic.json").display().to_string();
    for test_case in test_cases {
        let arguments: Vec<String> = test_case
            .arguments
            .iter()
            .map(|argument| argument.replace(TARGET, &target))
            .collect();
        let native: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let from_sqlbuild: Vec<&str> = ["--manifest", manifest.as_str()]
            .into_iter()
            .chain(native.iter().copied())
            .collect();
        let (code, stdout, stderr) = sqlmetric(&shop_root(), &native);
        let (sqlbuild_code, sqlbuild_stdout, sqlbuild_stderr) = sqlmetric_in_tests(&from_sqlbuild);
        assert_eq!(
            (code, sqlbuild_code),
            (test_case.expected_code, test_case.expected_code),
            "{}: {stderr} {sqlbuild_stderr}",
            test_case.description
        );
        assert_eq!(sqlbuild_stdout, stdout, "{}", test_case.description);
        assert_eq!(sqlbuild_stderr, stderr, "{}", test_case.description);
    }
}
