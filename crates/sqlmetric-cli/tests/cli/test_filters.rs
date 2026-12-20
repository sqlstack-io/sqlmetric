//! `sqlmetric query` with filters on a metric per entity or on a date part, in the native shop, against MetricFlow's answers.

use crate::helpers::{canonical, derived_answer, native_shop_warehouse, shop_root, sqlmetric};
use crate::test_types::{ParityQuery, RecordedAnswerTestCase};

#[test]
fn given_filters_on_a_metric_or_a_date_part_in_the_native_shop_when_queried_then_rows_match_metricflow()
 {
    let test_cases = [
        RecordedAnswerTestCase {
            description: "a metric filtered by customers' order counts over all time, inside a two-month window",
            arguments: &[
                "--metrics",
                "orders.revenue,orders.repeat_customer_revenue",
                "--group-by",
                "customer__plan_tier",
                "--start-time",
                "2025-03-01",
                "--end-time",
                "2025-04-30",
            ],
            group_by: 1,
            expected_header: "customer__plan_tier,orders.revenue,orders.repeat_customer_revenue",
            expected_sql: "SELECT customer__plan_tier, revenue AS \"orders.revenue\", \
                repeat_customer_revenue AS \"orders.repeat_customer_revenue\" FROM REPEAT_CUSTOMERS",
        },
        RecordedAnswerTestCase {
            description: "a metric filtered to Monday to Friday, by week",
            arguments: &[
                "--metrics",
                "orders.revenue,orders.weekday_revenue",
                "--group-by",
                "metric_time__week",
                "--start-time",
                "2025-02-24",
                "--end-time",
                "2025-03-30",
            ],
            group_by: 1,
            expected_header: "metric_time__week,orders.revenue,orders.weekday_revenue",
            expected_sql: "SELECT strftime(metric_time__week, '%Y-%m-%d %H:%M:%S') AS metric_time__week, \
                revenue AS \"orders.revenue\", weekday_revenue AS \"orders.weekday_revenue\" FROM WEEKDAYS",
        },
        RecordedAnswerTestCase {
            description: "a query filter on another model's metric per customer",
            arguments: &[
                "--metrics",
                "orders.revenue,orders.order_count",
                "--group-by",
                "customer__region__region_name",
                "--where",
                "customer__sessions.session_count >= 10",
            ],
            group_by: 1,
            expected_header: "customer__region__region_name,orders.revenue,orders.order_count",
            expected_sql: "SELECT customer__region__region_name, revenue AS \"orders.revenue\", \
                order_count AS \"orders.order_count\" FROM FREQUENT_VISITORS",
        },
        RecordedAnswerTestCase {
            description: "query filters on the day of week and the month, by year",
            arguments: &[
                "--metrics",
                "orders.revenue,orders.order_count",
                "--group-by",
                "metric_time__year",
                "--where",
                "EXTRACT(isodow FROM metric_time__day) = 1",
                "--where",
                "EXTRACT(month FROM metric_time__day) IN (1, 12)",
            ],
            group_by: 1,
            expected_header: "metric_time__year,orders.revenue,orders.order_count",
            expected_sql: "SELECT strftime(metric_time__year, '%Y-%m-%d %H:%M:%S') AS metric_time__year, \
                revenue AS \"orders.revenue\", order_count AS \"orders.order_count\" FROM WINTER_MONDAYS",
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
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            stdout.lines().next(),
            Some(test_case.expected_header),
            "{}",
            test_case.description
        );
        let columns: Vec<String> = test_case
            .expected_header
            .split(',')
            .map(str::to_owned)
            .collect();
        let query = ParityQuery {
            view: None,
            metrics: columns[test_case.group_by..].to_vec(),
            group_by: columns[..test_case.group_by].to_vec(),
            filters: Vec::new(),
            start_time: None,
            end_time: None,
        };
        assert_eq!(
            canonical(&query, &stdout),
            canonical(&query, &derived_answer(test_case.expected_sql)),
            "{}",
            test_case.description
        );
    }
}
