//! `sqlmetric query` on the MetricFlow shop: each parity query answers as MetricFlow recorded it.

use crate::helpers::{
    canonical, native_shop_warehouse, parity_arguments, parity_query, parity_query_names,
    recorded_answer, shop_root, shop_warehouse, sqlmetric_in_tests,
};
use crate::test_types::{DialectTestCase, ParityTestCase, WarehouseTestCase};

const SHOP: &str = "projects/shop_metricflow/semantic_manifest.json";

#[test]
fn given_a_target_when_compiling_bigquery_then_the_result_schema_restores_logical_names() {
    let test_cases = [DialectTestCase {
        description: "restore the logical label from the returned field and compile output",
        arguments: &[
            "compile",
            "--metrics=orders.revenue",
            "--dialect=bigquery",
            "--json",
        ],
        expected_code: 0,
        expected_prefix: "orders.revenue",
        expected_stderr: vec![],
    }];
    let warehouse = native_shop_warehouse();
    let target = warehouse.path().join("shop.duckdb");
    for test_case in test_cases {
        let mut arguments = test_case.arguments.to_vec();
        arguments.extend(["--target", target.to_str().expect("path")]);
        let (code, stdout, stderr) = crate::helpers::sqlmetric(&shop_root(), &arguments);
        assert_eq!(
            code, test_case.expected_code,
            "{}: {stderr}",
            test_case.description
        );
        let compiled: serde_json::Value = serde_json::from_str(&stdout).expect("compile output");
        let fields = compiled["output_mapping"].as_object().expect("mapping");
        let logical = fields
            .iter()
            .find(|(_, physical)| *physical == "orders__revenue")
            .map(|(name, _)| name.as_str());
        assert_eq!(
            logical,
            Some(test_case.expected_prefix),
            "{}",
            test_case.description
        );
        assert_eq!(
            compiled["columns"][0].as_str(),
            logical,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_shop_and_parity_when_compiling_with_target_then_only_clickhouse_refuses() {
    let test_cases = [
        WarehouseTestCase {
            description: "snowflake",
            expected_counts: [44, 51],
        },
        WarehouseTestCase {
            description: "bigquery",
            expected_counts: [44, 51],
        },
        WarehouseTestCase {
            description: "databricks",
            expected_counts: [44, 51],
        },
        WarehouseTestCase {
            description: "clickhouse",
            expected_counts: [0, 0],
        },
    ];
    let warehouse = native_shop_warehouse();
    let target = warehouse.path().join("shop.duckdb");
    let project = sqlmetric::load_project(&shop_root()).expect("shop").project;
    let mut native = Vec::new();
    for metric in project.metrics.iter().filter(|metric| !metric.hidden) {
        let name = metric.model.as_ref().map_or_else(
            || metric.name.clone(),
            |model| format!("{model}.{}", metric.name),
        );
        let mut args = vec![format!("--metrics={name}")];
        args.extend(
            matches!(
                metric.name.as_str(),
                "revenue_last_year"
                    | "revenue_yoy_growth"
                    | "revenue_ytd"
                    | "revenue_rolling_28d"
                    | "revenue_to_date"
                    | "revenue_since_month_start"
                    | "stock_at_month_start"
            )
            .then(|| "--group-by=metric_time__month".to_owned()),
        );
        native.push((name, args));
    }
    for view in project.views {
        let mut args = vec![format!("--view={}", view.name)];
        args.extend((view.name == "regional_sales").then(|| "--context=region=North".to_owned()));
        native.push((format!("view.{}", view.name), args));
    }
    let parity: Vec<_> = parity_query_names()
        .into_iter()
        .map(|name| {
            let args = parity_arguments(&parity_query(&name));
            (name, args)
        })
        .collect();
    assert_eq!([native.len(), parity.len()], [44, 51]);
    for test_case in test_cases {
        let dialect = test_case.description;
        let mut counts = [0, 0];
        for (index, (source, cases)) in [
            (["--project-dir", "projects/shop"], &native),
            (["--manifest", SHOP], &parity),
        ]
        .into_iter()
        .enumerate()
        {
            for (name, args) in cases {
                let mut flags = vec![
                    "compile",
                    "--target",
                    target.to_str().expect("path"),
                    "--dialect",
                    dialect,
                ];
                flags.extend(source);
                flags.extend(args.iter().map(String::as_str));
                let (code, _, error) = sqlmetric_in_tests(&flags);
                let reason =
                    (dialect == "clickhouse").then_some("ClickHouse support is in progress");
                assert!(
                    reason.map_or(code == 0, |message| code == 4
                        && error.contains("SM013")
                        && error.contains(message)),
                    "{} {name}: expected {reason:?}, got {code}: {error}",
                    test_case.description
                );
                counts[index] += usize::from(code == 0);
            }
        }
        assert_eq!(
            counts, test_case.expected_counts,
            "{}",
            test_case.description
        );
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
            description: "revenue_previous_day_by_month",
            expected_answer: "metricflow/revenue_previous_day_by_month.csv",
        },
        ParityTestCase {
            description: "time_filters_through_the_spine",
            expected_answer: "metricflow/time_filters_through_the_spine.csv",
        },
        ParityTestCase {
            description: "revenue_to_date_by_channel",
            expected_answer: "metricflow/revenue_to_date_by_channel.csv",
        },
        ParityTestCase {
            description: "filled_rolling_revenue_by_day",
            expected_answer: "metricflow/filled_rolling_revenue_by_day.csv",
        },
        ParityTestCase {
            description: "filled_rolling_revenue_by_day_and_channel",
            expected_answer: "metricflow/filled_rolling_revenue_by_day_and_channel.csv",
        },
        ParityTestCase {
            description: "filled_rolling_revenue_by_month",
            expected_answer: "metricflow/filled_rolling_revenue_by_month.csv",
        },
        ParityTestCase {
            description: "monthly_targets_cumulative_by_month",
            expected_answer: "metricflow/monthly_targets_cumulative_by_month.csv",
        },
        ParityTestCase {
            description: "monthly_targets_cumulative_by_quarter",
            expected_answer: "metricflow/monthly_targets_cumulative_by_quarter.csv",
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
            description: "stock_on_hand_last_month",
            expected_answer: "metricflow/stock_on_hand_last_month.csv",
        },
        ParityTestCase {
            description: "units_by_order_line",
            expected_answer: "metricflow/units_by_order_line.csv",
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
        ParityTestCase {
            description: "revenue_since_month_start_by_day",
            expected_answer: "metricflow/revenue_since_month_start_by_day.csv",
        },
        ParityTestCase {
            description: "revenue_since_month_start_by_month",
            expected_answer: "metricflow/revenue_since_month_start_by_month.csv",
        },
        ParityTestCase {
            description: "stock_at_month_start_by_day",
            expected_answer: "metricflow/stock_at_month_start_by_day.csv",
        },
        ParityTestCase {
            description: "conversion_by_month",
            expected_answer: "metricflow/conversion_by_month.csv",
        },
        ParityTestCase {
            description: "conversion_from_sale_pages_by_quarter",
            expected_answer: "metricflow/conversion_from_sale_pages_by_quarter.csv",
        },
        ParityTestCase {
            description: "conversion_by_day_in_march",
            expected_answer: "metricflow/conversion_by_day_in_march.csv",
        },
        ParityTestCase {
            description: "repeat_customer_revenue_by_plan_tier",
            expected_answer: "metricflow/repeat_customer_revenue_by_plan_tier.csv",
        },
        ParityTestCase {
            description: "weekday_revenue_by_week",
            expected_answer: "metricflow/weekday_revenue_by_week.csv",
        },
        ParityTestCase {
            description: "monday_revenue_in_december_and_january",
            expected_answer: "metricflow/monday_revenue_in_december_and_january.csv",
        },
        ParityTestCase {
            description: "revenue_of_frequent_visitors_by_region",
            expected_answer: "metricflow/revenue_of_frequent_visitors_by_region.csv",
        },
        ParityTestCase {
            description: "revenue_since_month_start_by_week",
            expected_answer: "metricflow/revenue_since_month_start_by_week.csv",
        },
        ParityTestCase {
            description: "monthly_revenue_by_default_grain",
            expected_answer: "metricflow/monthly_revenue_by_default_grain.csv",
        },
        ParityTestCase {
            description: "derived_metric_default_grain",
            expected_answer: "metricflow/derived_metric_default_grain.csv",
        },
        ParityTestCase {
            description: "default_grain_in_a_where_filter",
            expected_answer: "metricflow/default_grain_in_a_where_filter.csv",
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
