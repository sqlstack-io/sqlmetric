//! `--order`, `--limit`, and `ORDER BY` and `LIMIT` in `--sql`: rows come in the order asked and stop at the limit, and only selected names may be ordered by.

use crate::helpers::{native_shop_warehouse, query_csv, shop_warehouse, sqlmetric_in_tests};
use crate::test_types::{ManifestRunTestCase, OrderTestCase, SavedQueryOverrideTestCase};

/// The MetricFlow shop manifest, from the tests directory.
const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_an_order_and_a_limit_when_querying_then_rows_come_in_that_order_and_stop_there() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let test_cases = [
        OrderTestCase {
            description: "without an order, rows sort by their values",
            arguments: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "order__channel",
            ],
            expected_channels: &["store", "web"],
        },
        OrderTestCase {
            description: "--order -orders.revenue puts the larger revenue first",
            arguments: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "order__channel",
                "--order",
                "-orders.revenue",
            ],
            expected_channels: &["web", "store"],
        },
        OrderTestCase {
            description: "ORDER BY 2 DESC LIMIT 1 keeps only the larger revenue",
            arguments: &[
                "--sql",
                "SELECT order__channel, orders.revenue FROM sales GROUP BY 1 ORDER BY 2 DESC LIMIT 1",
            ],
            expected_channels: &["web"],
        },
    ];
    for test_case in test_cases {
        let csv: String = query_csv(&target, test_case.arguments);
        let channels: Vec<&str> = csv
            .lines()
            .skip(1)
            .filter_map(|row| row.split(',').next())
            .collect();
        assert_eq!(
            channels, test_case.expected_channels,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_saved_query_when_a_query_sets_only_its_order_or_only_its_limit_then_the_saved_other_still_applies()
 {
    let warehouse = shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let test_cases = [
        SavedQueryOverrideTestCase {
            description: "--limit 5 keeps the saved order, revenue largest first",
            arguments: &["--limit", "5"],
            expected_rows: &[
                "2025-12-01 00:00:00,web,28970.60",
                "2025-11-01 00:00:00,web,25821.12",
                "2025-10-01 00:00:00,web,20760.71",
                "2025-08-01 00:00:00,web,17623.11",
                "2025-07-01 00:00:00,web,17125.15",
            ],
        },
        SavedQueryOverrideTestCase {
            description: "--order revenue keeps the saved limit of 3",
            arguments: &["--order", "revenue"],
            expected_rows: &[
                "2024-02-01 00:00:00,store,1383.11",
                "2024-03-01 00:00:00,store,1972.91",
                "2024-09-01 00:00:00,store,2254.20",
            ],
        },
    ];
    for test_case in test_cases {
        let arguments: Vec<&str> = [
            "--manifest",
            SHOP,
            "query",
            target.as_str(),
            "--view",
            "top_channel_months",
            "--format",
            "csv",
        ]
        .into_iter()
        .chain(test_case.arguments.iter().copied())
        .collect();
        let (code, stdout, stderr) = sqlmetric_in_tests(&arguments);
        let rows: Vec<&str> = stdout.lines().skip(1).collect();
        assert_eq!(
            (code, rows),
            (0, test_case.expected_rows.to_vec()),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
fn given_an_order_by_a_name_the_query_does_not_select_when_compiling_then_it_is_refused_naming_it()
{
    let test_cases = [
        ManifestRunTestCase {
            description: "semantic SQL",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT order__channel, revenue FROM sales GROUP BY 1 ORDER BY order__status",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec![
                "the query orders by order__status, which it does not select; order by a metric or dimension it selects: order__channel, revenue",
            ],
        },
        ManifestRunTestCase {
            description: "the structured flags",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--group-by",
                "order__channel",
                "--order",
                "-order__status",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["the query orders by order__status, which it does not select"],
        },
    ];
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(test_case.arguments);
        assert_eq!(
            (code, stdout.lines().next().unwrap_or_default()),
            (test_case.expected_code, test_case.expected_first_line),
            "{}: {stderr}",
            test_case.description
        );
        for part in &test_case.expected_stderr {
            assert!(stderr.contains(part), "{}: {stderr}", test_case.description);
        }
    }
}

#[test]
fn given_an_order_or_a_limit_when_compiling_for_another_warehouse_then_it_is_refused_rather_than_dropped()
 {
    let test_cases = [
        ManifestRunTestCase {
            description: "a limit alone",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--group-by",
                "order__channel",
                "--limit",
                "1",
                "--dialect",
                "bigquery",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["order and limit are not yet supported on BigQuery"],
        },
        ManifestRunTestCase {
            description: "semantic SQL",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT order__channel, revenue FROM sales GROUP BY 1 ORDER BY 2 DESC",
                "--dialect",
                "databricks",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["order and limit are not yet supported on Databricks"],
        },
        ManifestRunTestCase {
            description: "ClickHouse, which refuses every query for now",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--group-by",
                "order__channel",
                "--order",
                "-revenue",
                "--dialect",
                "clickhouse",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["ClickHouse support is in progress"],
        },
    ];
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(test_case.arguments);
        assert_eq!(
            (code, stdout.lines().next().unwrap_or_default()),
            (test_case.expected_code, test_case.expected_first_line),
            "{}: {stderr}",
            test_case.description
        );
        for part in &test_case.expected_stderr {
            assert!(stderr.contains(part), "{}: {stderr}", test_case.description);
        }
    }
}
