//! `sqlmetric compile --metrics` and `sqlmetric query`: planning metric queries and answering them on DuckDB.

use crate::helpers::{
    canonical, ledger_root, ledger_warehouse, mismatched, native_shop_warehouse, parity_arguments,
    parity_query, parity_query_names, parquet_contents, recorded_answer, shop_root, shop_warehouse,
    sqlmetric, sqlmetric_in_tests,
};
use crate::test_types::{
    JsonRowsTestCase, ManifestRunTestCase, OutputOntoTargetTestCase, ParityTestCase,
    ParquetTestCase, PercentileTestCase, QueryOutputTestCase, RlsTestCase, ViewEquivalenceTestCase,
};

const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_metric_queries_when_compiling_then_sql_or_the_problem_is_printed() {
    let test_cases = [
        ManifestRunTestCase {
            description: "a metric by month prints its SQL and exits 0",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--group-by",
                "metric_time__month",
            ],
            expected_code: 0,
            expected_first_line: "WITH b0_rows AS (",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a group-by without metrics is a usage error",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--group-by",
                "metric_time__month",
            ],
            expected_code: 64,
            expected_first_line: "",
            expected_stderr: vec!["error: a metric query needs --metrics, --view or --sql"],
        },
        ManifestRunTestCase {
            description: "an unknown metric is an invalid query",
            arguments: &["--manifest", SHOP, "compile", "--metrics", "revenu"],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["revenu"],
        },
        ManifestRunTestCase {
            description: "an unclosed where template is an invalid query",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--where",
                "{{ Dimension('customer__is_employee') = false",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["error: --where"],
        },
        ManifestRunTestCase {
            description: "a view refuses metrics and dimensions it does not offer, naming what it does",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--view",
                "finance",
                "--metrics",
                "revenue,order_count",
                "--group-by",
                "order__status",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec![
                "view \"finance\" does not offer metric \"order_count\"; it offers net_revenue, refund_rate, revenue, refunded_amount",
                "view \"finance\" does not offer dimension \"order__status\"; it offers metric_time__month, order__channel",
            ],
        },
        ManifestRunTestCase {
            description: "metric time without a grain is refused when the view offers it by month",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--view",
                "finance",
                "--metrics",
                "revenue",
                "--group-by",
                "metric_time",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["view \"finance\" does not offer dimension \"metric_time\""],
        },
        ManifestRunTestCase {
            description: "duckdb, the default dialect, prints the planner's own SQL",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--dialect",
                "duckdb",
            ],
            expected_code: 0,
            expected_first_line: "WITH b0_rows AS (",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "a dialect without a proven translation is refused, not guessed",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--dialect",
                "bigquery",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec![
                "error[SM013]: the query has no proven translation to BigQuery yet",
            ],
        },
        ManifestRunTestCase {
            description: "query runs on DuckDB, so another dialect is a usage error",
            arguments: &[
                "--manifest",
                SHOP,
                "query",
                "--metrics",
                "revenue",
                "--dialect",
                "databricks",
                "--target",
                "projects/nothing_here.duckdb",
            ],
            expected_code: 64,
            expected_first_line: "",
            expected_stderr: vec!["error: query runs on DuckDB"],
        },
        ManifestRunTestCase {
            description: "semantic SQL returns its columns in its select order",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue, order__channel FROM sales GROUP BY 2",
            ],
            expected_code: 0,
            expected_first_line: "SELECT \"revenue\", \"order__channel\"",
            expected_stderr: Vec::new(),
        },
        ManifestRunTestCase {
            description: "semantic SQL must group by exactly its dimensions",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT order__channel, revenue FROM sales",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec![
                "GROUP BY must list exactly the selected dimensions (order__channel)",
            ],
        },
        ManifestRunTestCase {
            description: "semantic SQL refuses clauses it cannot honour, such as ORDER BY",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT order__channel, revenue FROM sales GROUP BY 1 ORDER BY 1",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["takes SELECT, FROM, WHERE and GROUP BY only"],
        },
        ManifestRunTestCase {
            description: "semantic SQL selects metrics by name, not aggregates of them",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT SUM(revenue) FROM sales",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["select metrics and dimensions by name"],
        },
        ManifestRunTestCase {
            description: "semantic SQL reads one view by name",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM marts.sales",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["reads FROM one semantic view, by its name alone"],
        },
        ManifestRunTestCase {
            description: "a semantic WHERE may not read other rows through a subquery",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM sales WHERE EXISTS (SELECT 1 FROM main_marts.fct_orders)",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["a exists node reads beyond them"],
        },
        ManifestRunTestCase {
            description: "a semantic WHERE may not read columns by pattern",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM sales WHERE COLUMNS('c.*') IS NOT NULL",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["a columns node reads beyond them"],
        },
        ManifestRunTestCase {
            description: "a semantic WHERE may not read the session's settings",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM sales WHERE current_setting('temp_directory') LIKE '%shop%'",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["a session node reads beyond them"],
        },
        ManifestRunTestCase {
            description: "a semantic query selects something",
            arguments: &["--manifest", SHOP, "compile", "--sql", "SELECT FROM sales"],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["selects at least one metric"],
        },
        ManifestRunTestCase {
            description: "a view is read by its name alone, without modifiers",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM ONLY sales",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["reads FROM one semantic view, by its name alone"],
        },
        ManifestRunTestCase {
            description: "a --where filter may not read other rows through a subquery",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "revenue",
                "--where",
                "(SELECT count(*) FROM main_marts.dim_customers) > 0",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["a subquery node reads beyond them"],
        },
        ManifestRunTestCase {
            description: "semantic SQL with other query flags is a usage error",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--sql",
                "SELECT revenue FROM sales",
                "--metrics",
                "revenue",
            ],
            expected_code: 64,
            expected_first_line: "",
            expected_stderr: vec!["cannot be used with"],
        },
        ManifestRunTestCase {
            description: "parquet is written to a file, so it needs --output",
            arguments: &[
                "--manifest",
                SHOP,
                "query",
                "--metrics",
                "revenue",
                "--format",
                "parquet",
                "--target",
                "projects/nothing_here.duckdb",
            ],
            expected_code: 64,
            expected_first_line: "",
            expected_stderr: vec!["error: --format parquet writes a file; name it with --output"],
        },
        ManifestRunTestCase {
            description: "an unknown view is an invalid query",
            arguments: &["--manifest", SHOP, "compile", "--view", "nope"],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec!["the query names view \"nope\", which is not defined"],
        },
        ManifestRunTestCase {
            description: "a median of a column the manifest gives no type names the fix",
            arguments: &[
                "--manifest",
                SHOP,
                "compile",
                "--metrics",
                "median_order_value",
            ],
            expected_code: 4,
            expected_first_line: "",
            expected_stderr: vec![
                "error[SM015]",
                "run `sqlmetric query` against a target that holds \"shop\".\"main_marts\".\"fct_orders\", or compile from a SQLBuild project",
            ],
        },
        ManifestRunTestCase {
            description: "a missing database is an execution failure",
            arguments: &[
                "--manifest",
                SHOP,
                "query",
                "--metrics",
                "revenue",
                "--target",
                "projects/nothing_here.duckdb",
            ],
            expected_code: 5,
            expected_first_line: "",
            expected_stderr: vec!["error: cannot open projects/nothing_here.duckdb"],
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
fn given_the_shop_warehouse_when_querying_then_each_format_prints_the_rows() {
    let test_cases = [
        QueryOutputTestCase {
            description: "csv has a header row and one line per row",
            format: "csv",
            expected_stdout: "order__channel,order__status,revenue,order_count\n\
                store,completed,107765.76,455\n\
                store,returned,5758.46,24\n\
                web,completed,258720.70,1059\n\
                web,returned,16420.59,62\n",
        },
        QueryOutputTestCase {
            description: "table aligns the columns under a rule",
            format: "table",
            expected_stdout: "order__channel  order__status  revenue    order_count\n\
                --------------  -------------  ---------  -----------\n\
                store           completed      107765.76  455\n\
                store           returned       5758.46    24\n\
                web             completed      258720.70  1059\n\
                web             returned       16420.59   62\n",
        },
    ];
    let warehouse = shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(&[
            "--manifest",
            SHOP,
            "query",
            "--metrics",
            "revenue,order_count",
            "--group-by",
            "order__channel,order__status",
            "--target",
            &target,
            "--format",
            test_case.format,
        ]);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_the_shop_warehouse_when_querying_as_json_then_metrics_are_numbers() {
    let test_cases = [
        JsonRowsTestCase {
            description: "returned orders give one object per channel",
            filter: "{{ Dimension('order__status') }} = 'returned'",
            expected_stdout: "[\n  \
                {\"order__channel\": \"store\", \"revenue\": 5758.46, \"order_count\": 24},\n  \
                {\"order__channel\": \"web\", \"revenue\": 16420.59, \"order_count\": 62}\n]\n",
        },
        JsonRowsTestCase {
            description: "a filter nothing passes gives an empty array",
            filter: "{{ Dimension('order__status') }} = 'lost'",
            expected_stdout: "[]\n",
        },
    ];
    let warehouse = shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(&[
            "--manifest",
            SHOP,
            "query",
            "--metrics",
            "revenue,order_count",
            "--group-by",
            "order__channel",
            "--where",
            test_case.filter,
            "--target",
            &target,
            "--format",
            "json",
        ]);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
        serde_json::from_str::<serde_json::Value>(&stdout).expect("JSON");
    }
}

#[test]
fn given_each_parity_query_when_answered_on_the_shop_warehouse_then_rows_match_the_recorded_answer()
{
    let test_cases = [
        ParityTestCase {
            description: "revenue_by_month",
            expected_answer: "metricflow/revenue_by_month.csv",
        },
        ParityTestCase {
            description: "revenue_by_channel_and_status",
            expected_answer: "metricflow/revenue_by_channel_and_status.csv",
        },
        ParityTestCase {
            description: "revenue_by_week_and_day_boundaries",
            expected_answer: "metricflow/revenue_by_week_and_day_boundaries.csv",
        },
        ParityTestCase {
            description: "order_value_distribution",
            expected_answer: "exact/order_value_distribution.csv",
        },
        ParityTestCase {
            description: "revenue_by_region_two_hops",
            expected_answer: "metricflow/revenue_by_region_two_hops.csv",
        },
        ParityTestCase {
            description: "revenue_by_store_format",
            expected_answer: "metricflow/revenue_by_store_format.csv",
        },
        ParityTestCase {
            description: "revenue_by_plan_tier",
            expected_answer: "metricflow/revenue_by_plan_tier.csv",
        },
        ParityTestCase {
            description: "revenue_excluding_employees",
            expected_answer: "metricflow/revenue_excluding_employees.csv",
        },
        ParityTestCase {
            description: "web_revenue_by_month",
            expected_answer: "metricflow/web_revenue_by_month.csv",
        },
        ParityTestCase {
            description: "average_order_value_by_region",
            expected_answer: "metricflow/average_order_value_by_region.csv",
        },
        ParityTestCase {
            description: "net_revenue_by_month",
            expected_answer: "metricflow/net_revenue_by_month.csv",
        },
        ParityTestCase {
            description: "conversion_rate_by_region",
            expected_answer: "metricflow/conversion_rate_by_region.csv",
        },
        ParityTestCase {
            description: "sessions_by_device",
            expected_answer: "metricflow/sessions_by_device.csv",
        },
        ParityTestCase {
            description: "revenue_year_over_year",
            expected_answer: "metricflow/revenue_year_over_year.csv",
        },
        ParityTestCase {
            description: "revenue_cumulative_by_month",
            expected_answer: "metricflow/revenue_cumulative_by_month.csv",
        },
        ParityTestCase {
            description: "revenue_cumulative_by_day",
            expected_answer: "metricflow/revenue_cumulative_by_day.csv",
        },
        ParityTestCase {
            description: "stock_on_hand_by_month",
            expected_answer: "metricflow/stock_on_hand_by_month.csv",
        },
        ParityTestCase {
            description: "units_sold_by_product",
            expected_answer: "metricflow/units_sold_by_product.csv",
        },
        ParityTestCase {
            description: "customers_by_signup_quarter",
            expected_answer: "metricflow/customers_by_signup_quarter.csv",
        },
        ParityTestCase {
            description: "revenue_total",
            expected_answer: "metricflow/revenue_total.csv",
        },
        ParityTestCase {
            description: "revenue_filled_by_day",
            expected_answer: "metricflow/revenue_filled_by_day.csv",
        },
        ParityTestCase {
            description: "rolling_customers_by_week",
            expected_answer: "metricflow/rolling_customers_by_week.csv",
        },
        ParityTestCase {
            description: "customers_by_plan_tier_at_signup",
            expected_answer: "metricflow/customers_by_plan_tier_at_signup.csv",
        },
        ParityTestCase {
            description: "paid_plan_ratios_from_march",
            expected_answer: "metricflow/paid_plan_ratios_from_march.csv",
        },
        ParityTestCase {
            description: "sales_saved_query",
            expected_answer: "metricflow/sales_saved_query.csv",
        },
        ParityTestCase {
            description: "finance_saved_query",
            expected_answer: "metricflow/finance_saved_query.csv",
        },
        ParityTestCase {
            description: "merchandising_saved_query",
            expected_answer: "metricflow/merchandising_saved_query.csv",
        },
    ];
    let described: Vec<&str> = test_cases
        .iter()
        .map(|test_case| test_case.description)
        .collect();
    assert_eq!(
        described,
        parity_query_names(),
        "every query in queries.toml has a case"
    );
    let warehouse = shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let query = parity_query(test_case.description);
        let mut arguments: Vec<String> = vec![
            "--manifest".to_owned(),
            SHOP.to_owned(),
            "query".to_owned(),
            format!("--target={target}"),
            "--format=csv".to_owned(),
        ];
        arguments.extend(parity_arguments(&query));
        let borrowed: Vec<&str> = arguments.iter().map(String::as_str).collect();
        let (code, stdout, stderr) = sqlmetric_in_tests(&borrowed);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            stdout.lines().next(),
            recorded_answer(test_case.expected_answer).lines().next(),
            "{}: the columns, in order",
            test_case.description
        );
        assert_eq!(
            canonical(&query, &stdout),
            recorded_answer(test_case.expected_answer),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_view_when_querying_then_it_answers_as_its_default_filters_and_defaults_written_out() {
    let test_cases = [
        ViewEquivalenceTestCase {
            description: "a narrowed view query applies the view's where filter",
            arguments: &[
                "--view",
                "sales",
                "--metrics",
                "revenue,order_count",
                "--group-by",
                "order__channel,metric_time__quarter",
            ],
            expected_same_as: &[
                "--metrics",
                "revenue,order_count",
                "--group-by",
                "order__channel,metric_time__quarter",
                "--where",
                "{{ Dimension('customer__is_employee') }} = false",
            ],
        },
        ViewEquivalenceTestCase {
            description: "semantic SQL asks its view, grouped by position, with its WHERE as a filter",
            arguments: &[
                "--sql",
                "SELECT order__channel, revenue FROM sales WHERE order__status = 'returned' GROUP BY 1",
            ],
            expected_same_as: &[
                "--view",
                "sales",
                "--metrics",
                "revenue",
                "--group-by",
                "order__channel",
                "--where",
                "{{ Dimension('order__status') }} = 'returned'",
            ],
        },
        ViewEquivalenceTestCase {
            description: "a comment ending the WHERE leaves the view's default filter in force",
            arguments: &[
                "--sql",
                "SELECT order__channel, revenue FROM sales WHERE order__status = 'returned' -- returns\nGROUP BY 1",
            ],
            expected_same_as: &[
                "--view",
                "sales",
                "--metrics",
                "revenue",
                "--group-by",
                "order__channel",
                "--where",
                "{{ Dimension('order__status') }} = 'returned'",
            ],
        },
        ViewEquivalenceTestCase {
            description: "semantic SQL without dimensions reads one row",
            arguments: &["--sql", "SELECT revenue, refunded_amount FROM finance"],
            expected_same_as: &["--view", "finance", "--metrics", "revenue,refunded_amount"],
        },
        ViewEquivalenceTestCase {
            description: "a whole view reads all its metrics by all its dimensions",
            arguments: &["--view", "finance"],
            expected_same_as: &[
                "--metrics",
                "net_revenue,refund_rate,revenue,refunded_amount",
                "--group-by",
                "metric_time__month,order__channel",
            ],
        },
    ];
    let warehouse = shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    let common: [&str; 7] = [
        "--manifest",
        SHOP,
        "query",
        "--target",
        &target,
        "--format",
        "csv",
    ];
    for test_case in test_cases {
        let viewed: Vec<&str> = common.iter().chain(test_case.arguments).copied().collect();
        let (code, stdout, stderr) = sqlmetric_in_tests(&viewed);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            stdout,
            sqlmetric_in_tests(
                &common
                    .iter()
                    .chain(test_case.expected_same_as)
                    .copied()
                    .collect::<Vec<&str>>()
            )
            .1,
            "{}",
            test_case.description
        );
        assert!(
            stdout.lines().count() > 1,
            "{}: rows",
            test_case.description
        );
    }
}

#[test]
fn given_the_shop_warehouse_when_writing_parquet_then_the_file_keeps_the_types_and_sorted_rows() {
    let test_cases = [ParquetTestCase {
        description: "decimal revenue and integer counts by channel, sorted",
        arguments: &[
            "--metrics",
            "revenue,order_count",
            "--group-by",
            "order__channel",
        ],
        expected_types: &["VARCHAR", "DECIMAL(38,2)", "BIGINT"],
        expected_rows: "order__channel,revenue,order_count\nstore,113524.22,479\nweb,275141.29,1121\n",
    }];
    let warehouse = shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let output = warehouse.path().join("result.parquet");
        let output_text: String = output.display().to_string();
        let arguments: Vec<&str> = ["--manifest", SHOP, "query", "--target", &target]
            .into_iter()
            .chain(test_case.arguments.iter().copied())
            .chain(["--format", "parquet", "--output", &output_text])
            .collect();
        let (code, stdout, stderr) = sqlmetric_in_tests(&arguments);
        assert_eq!(
            (code, stdout.as_str()),
            (0, ""),
            "{}: {stderr}",
            test_case.description
        );
        let (types, rows) = parquet_contents(&output);
        assert_eq!(types, test_case.expected_types, "{}", test_case.description);
        assert_eq!(rows, test_case.expected_rows, "{}", test_case.description);
    }
}

#[test]
fn given_the_shop_warehouse_when_the_output_is_the_target_then_it_is_refused_and_kept() {
    let test_cases = [
        OutputOntoTargetTestCase {
            description: "csv to the database file itself",
            format: "csv",
            output_name: "shop.duckdb",
            expected_code: 64,
        },
        OutputOntoTargetTestCase {
            description: "parquet to the database file itself",
            format: "parquet",
            output_name: "shop.duckdb",
            expected_code: 64,
        },
        OutputOntoTargetTestCase {
            description: "csv to a hard link of the database",
            format: "csv",
            output_name: "hard.duckdb",
            expected_code: 64,
        },
    ];
    let warehouse = shop_warehouse();
    let target = warehouse.path().join("shop.duckdb");
    std::fs::hard_link(&target, warehouse.path().join("hard.duckdb")).expect("hard link");
    let target_text: String = target.display().to_string();
    let size: u64 = std::fs::metadata(&target).expect("warehouse").len();
    for test_case in test_cases {
        let output: String = warehouse
            .path()
            .join(test_case.output_name)
            .display()
            .to_string();
        let (code, stdout, stderr) = sqlmetric_in_tests(&[
            "--manifest",
            SHOP,
            "query",
            "--metrics",
            "revenue",
            "--target",
            &target_text,
            "--format",
            test_case.format,
            "--output",
            &output,
        ]);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(stdout, "", "{}", test_case.description);
        assert_eq!(
            std::fs::metadata(&target).expect("warehouse").len(),
            size,
            "{}: the warehouse is unchanged",
            test_case.description
        );
    }
}

#[test]
fn given_a_view_with_an_rls_rule_when_querying_then_only_the_callers_region_returns() {
    let header = "customer__region__region_name,orders.revenue,orders.order_count\n";
    let test_cases = [
        RlsTestCase {
            description: "the caller's region is the only row",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--context",
                "region=DACH",
            ],
            expected_code: 0,
            expected_stdout: "customer__region__region_name,orders.revenue,orders.order_count\nDACH,72961.05,304\n",
            expected_stderr: "",
        },
        RlsTestCase {
            description: "the rule applies when the query does not group by the region",
            arguments: &["--group-by", "orders.channel", "--context", "region=DACH"],
            expected_code: 0,
            expected_stdout: "orders.channel,orders.revenue,orders.order_count\nstore,22305.64,98\nweb,50655.41,206\n",
            expected_stderr: "",
        },
        RlsTestCase {
            description: "a filter cannot widen the rule with OR",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--where",
                "customer__region__region_name = 'North' OR TRUE",
                "--context",
                "region=DACH",
            ],
            expected_code: 0,
            expected_stdout: "customer__region__region_name,orders.revenue,orders.order_count\nDACH,72961.05,304\n",
            expected_stderr: "",
        },
        RlsTestCase {
            description: "a value is a literal, so SQL in it matches nothing",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--context",
                "region=DACH' OR '1'='1",
            ],
            expected_code: 0,
            expected_stdout: header,
            expected_stderr: "",
        },
        RlsTestCase {
            description: "a query's own filter cannot read the caller context",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--where",
                "starts_with(@@CTX:region, 'D')",
                "--context",
                "region=DACH",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "is not valid SQL",
        },
        RlsTestCase {
            description: "a JSON string value stays text",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--context",
                "region=\"DACH\"",
            ],
            expected_code: 0,
            expected_stdout: "customer__region__region_name,orders.revenue,orders.order_count\nDACH,72961.05,304\n",
            expected_stderr: "",
        },
        RlsTestCase {
            description: "a context key given twice is refused",
            arguments: &[
                "--group-by",
                "customer__region__region_name",
                "--context",
                "region=DACH",
                "--context",
                "region=North",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error: --context names a key twice",
        },
        RlsTestCase {
            description: "without the value the query is refused, naming it",
            arguments: &["--group-by", "customer__region__region_name"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "view \"regional_sales\" reads \"region\" from the caller context, which does not hold it",
        },
    ];
    let warehouse = native_shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let arguments: Vec<&str> = [
            "query",
            "--view",
            "regional_sales",
            "--metrics",
            "orders.revenue",
            "--metrics",
            "orders.order_count",
            "--target",
            &target,
            "--format",
            "csv",
        ]
        .into_iter()
        .chain(test_case.arguments.iter().copied())
        .collect();
        let (code, stdout, stderr) = sqlmetric(&shop_root(), &arguments);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
        assert!(
            stderr.contains(test_case.expected_stderr),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
fn given_a_view_with_an_rls_rule_when_asking_in_semantic_sql_then_the_rule_still_applies() {
    let test_cases = [
        RlsTestCase {
            description: "a Semantic SQL query of the view returns only the caller's region",
            arguments: &[
                "--sql",
                "SELECT customer__region__region_name, orders.revenue FROM regional_sales GROUP BY 1",
                "--context",
                "region=DACH",
            ],
            expected_code: 0,
            expected_stdout: "customer__region__region_name,orders.revenue\nDACH,72961.05\n",
            expected_stderr: "",
        },
        RlsTestCase {
            description: "a Semantic SQL WHERE cannot widen the rule with OR",
            arguments: &[
                "--sql",
                "SELECT customer__region__region_name, orders.revenue FROM regional_sales \
                 WHERE customer__region__region_name = 'North' OR TRUE GROUP BY 1",
                "--context",
                "region=DACH",
            ],
            expected_code: 0,
            expected_stdout: "customer__region__region_name,orders.revenue\nDACH,72961.05\n",
            expected_stderr: "",
        },
    ];
    let warehouse = native_shop_warehouse();
    let target: String = warehouse.path().join("shop.duckdb").display().to_string();
    for test_case in test_cases {
        let arguments: Vec<&str> = ["query", "--target", &target, "--format", "csv"]
            .into_iter()
            .chain(test_case.arguments.iter().copied())
            .collect();
        let (code, stdout, stderr) = sqlmetric(&shop_root(), &arguments);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
        assert!(
            stderr.contains(test_case.expected_stderr),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
fn given_decimal_postings_when_querying_percentiles_then_they_match_exact_answers() {
    let posting =
        |account, amount, running_total| (account, [amount, running_total, "0", "0", "0"]);
    let small: Vec<(&str, [&str; 5])> = vec![
        posting("crossing", "-1.00", "999999999999.98"),
        posting("crossing", "0.00", "999999999999.99"),
        posting("half_up", "0.00", "-999999999999.99"),
        posting("half_up", "0.05", "-999999999999.98"),
        posting("negative_half", "-0.05", "0"),
        posting("negative_half", "0.00", "0"),
        posting("three", "-3.00", "0"),
        posting("three", "2.00", "0"),
        posting("three", "7.00", "0"),
    ];
    let wide = |account, balance, credit_limit, lifetime_total| {
        (account, ["0", "0", balance, credit_limit, lifetime_total])
    };
    let most_negative = wide(
        "max_negative",
        "-9999999999999999.99",
        "-999999999999999.999",
        "-999999999999999999999999999999999999.99",
    );
    let wide_rows: Vec<(&str, [&str; 5])> = vec![
        wide(
            "crossing",
            "-9999999999999999.99",
            "-999999999999999.999",
            "-999999999999999999999999999999999999.99",
        ),
        wide("crossing", "-0.03", "-0.003", "-0.03"),
        wide("crossing", "0.02", "0.002", "0.02"),
        wide(
            "crossing",
            "9999999999999999.99",
            "999999999999999.999",
            "999999999999999999999999999999999999.99",
        ),
        wide("crossing", "NULL", "NULL", "NULL"),
        wide("half_way", "-0.05", "-0.005", "-0.05"),
        wide("half_way", "-0.02", "-0.002", "-0.02"),
        most_negative,
        most_negative,
        wide(
            "max_negative",
            "-9999999999999999.98",
            "-999999999999999.998",
            "-999999999999999999999999999999999999.98",
        ),
        wide("ties", "7.25", "7.25", "7.25"),
        wide("ties", "7.25", "7.25", "7.25"),
        wide("ties", "7.25", "7.25", "7.25"),
        wide("ties", "-7.25", "-7.25", "-7.25"),
    ];
    let test_cases = [
        PercentileTestCase {
            description: "interpolations rounded half away from zero at the amount's scale",
            metrics: "postings.median_posting,postings.p90_posting",
            rows: small.clone(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.median_posting,postings.p90_posting\n\
                              crossing,-0.50,-0.10\n\
                              half_up,0.03,0.05\n\
                              negative_half,-0.03,-0.01\n\
                              three,2.00,6.00\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "a median half-way at 14 digits",
            metrics: "postings.median_running_total",
            rows: small.clone(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.median_running_total\n\
                              crossing,999999999999.99\n\
                              half_up,-999999999999.99\n\
                              negative_half,0.00\n\
                              three,0.00\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "an expression is refused, not guessed",
            metrics: "postings.p90_signed_posting",
            rows: small,
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM015]: metric \"postings.p90_signed_posting\": a median or \
                              interpolated percentile keeps its value's type only over a column, \
                              and \"amount * sign(amount)\" is an expression",
        },
        PercentileTestCase {
            description: "a DECIMAL(12, 2) P90 of 4,099 negative and 456 positive extremes",
            metrics: "postings.p90_posting",
            rows: std::iter::repeat_n(posting("extremes", "-9999999999.99", "0"), 4099)
                .chain(std::iter::repeat_n(
                    posting("extremes", "9999999999.99", "0"),
                    456,
                ))
                .collect(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.p90_posting\nextremes,2000000000.00\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "a DECIMAL(14, 2) P90 of 34 negative and 4 positive extremes",
            metrics: "postings.p90_running_total",
            rows: std::iter::repeat_n(posting("extremes", "0", "-999999999999.99"), 34)
                .chain(std::iter::repeat_n(
                    posting("extremes", "0", "999999999999.99"),
                    4,
                ))
                .collect(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.p90_running_total\n\
                              extremes,-400000000000.00\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "DECIMAL(18, 2) across zero, half-way, at its most negative and tied",
            metrics: "postings.median_balance,postings.p90_balance",
            rows: wide_rows.clone(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.median_balance,postings.p90_balance\n\
                              crossing,-0.01,7000000000000000.00\n\
                              half_way,-0.04,-0.02\n\
                              max_negative,-9999999999999999.99,-9999999999999999.98\n\
                              ties,7.25,7.25\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "a bare DECIMAL, read as DECIMAL(18, 3)",
            metrics: "postings.median_credit_limit,postings.p90_credit_limit",
            rows: wide_rows.clone(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.median_credit_limit,postings.p90_credit_limit\n\
                              crossing,-0.001,700000000000000.000\n\
                              half_way,-0.004,-0.002\n\
                              max_negative,-999999999999999.999,-999999999999999.998\n\
                              ties,7.250,7.250\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "DECIMAL(38, 2), the widest decimal, at its largest magnitudes",
            metrics: "postings.median_lifetime_total,postings.p90_lifetime_total",
            rows: wide_rows.clone(),
            expected_code: 0,
            expected_stdout: "postings.account,postings.median_lifetime_total,postings.p90_lifetime_total\n\
                              crossing,-0.01,700000000000000000000000000000000000.00\n\
                              half_way,-0.04,-0.02\n\
                              max_negative,-999999999999999999999999999999999999.99,\
                              -999999999999999999999999999999999999.98\n\
                              ties,7.25,7.25\n",
            expected_stderr: "",
        },
        PercentileTestCase {
            description: "a fraction too long for whole-number weights is refused, not overflowed",
            metrics: "postings.p_long_fraction_posting",
            rows: wide_rows.clone(),
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM015]: metric \"postings.p_long_fraction_posting\": a median \
                              or interpolated percentile of \"amount\" (DECIMAL(12, 2)) at \
                              0.00012345678901234567 has 20 decimal digits, and its exact \
                              interpolation takes at most 19",
        },
        PercentileTestCase {
            description: "a scale the interpolation cannot hold is refused, not rounded wrong",
            metrics: "postings.median_rate",
            rows: wide_rows,
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM015]: metric \"postings.median_rate\": a median or \
                              interpolated percentile of \"rate\" (DECIMAL(38, 38)) at 0.5 needs \
                              scale 39, and a decimal holds at most 38",
        },
    ];
    for test_case in test_cases {
        let warehouse = ledger_warehouse(&test_case.rows);
        let target: String = warehouse.path().join("ledger.duckdb").display().to_string();
        let arguments: [&str; 9] = [
            "query",
            "--metrics",
            test_case.metrics,
            "--group-by",
            "postings.account",
            "--target",
            &target,
            "--format",
            "csv",
        ];
        let (code, stdout, stderr) = sqlmetric(&ledger_root(), &arguments);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
        assert!(
            stderr.contains(test_case.expected_stderr),
            "{}: {stderr}",
            test_case.description
        );
    }
}
