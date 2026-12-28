//! `sqlmetric dev`'s aggregates of a semantic view's metrics: `SUM` of any metric, `MIN` of a `min` metric and `MAX` of a `max` metric return the metric, checked row for row against DuckDB over the warehouse's own tables; any other aggregate of a metric is refused, naming the ones it takes.

use crate::helpers::{
    block_on, csv_differences, dev_client, dev_csv, dev_server, extremes_project,
    native_shop_warehouse, warehouse_csv,
};
use crate::test_types::{DevRefusalTestCase, DevWarehouseParityTestCase};

#[test]
fn given_min_and_max_metrics_when_read_through_their_own_aggregate_over_dev_then_they_match_the_warehouse()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let project = extremes_project();
        let server = dev_server((project.path(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let orders: &str = "FROM marts.fct_orders WHERE status <> 'cancelled'";
        let test_cases = [
            DevWarehouseParityTestCase {
                description: "MIN of a min metric and MAX of a max metric by a dimension, beside SUM of revenue",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, MIN(\"orders.smallest_order\") AS smallest, \
                      MAX(\"orders.largest_order\") AS largest, SUM(\"orders.revenue\") AS revenue \
                      FROM order_sizes GROUP BY 1",
                expected_sql: "SELECT channel, min(net_amount) AS smallest, max(net_amount) AS largest, \
                               sum(net_amount) AS revenue {orders} GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "SUM of a min or max metric reads the metric too, as BI tools wrap every number in SUM",
                dev_arguments: &[],
                sql: "SELECT SUM(\"orders.smallest_order\") AS smallest, SUM(\"orders.largest_order\") AS largest \
                      FROM order_sizes",
                expected_sql: "SELECT min(net_amount) AS smallest, max(net_amount) AS largest {orders}",
            },
        ];
        for test_case in test_cases {
            let served: String = dev_csv(&client, test_case.sql).await;
            assert_eq!(
                csv_differences(
                    &served,
                    &warehouse_csv(
                        warehouse.path(),
                        &test_case.expected_sql.replace("{orders}", orders)
                    )
                ),
                Vec::<String>::new(),
                "{}:\n{served}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_an_aggregate_a_metric_does_not_take_when_asked_over_dev_then_it_is_refused_naming_those_it_takes()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let project = extremes_project();
        let server = dev_server((project.path(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "Tableau's range filter on all values of a sum metric asks for a range the view does not have",
                statement: "SELECT MIN(\"sales\".\"orders.revenue\") AS \"lower:none:orders.revenue:qk\",\n  \
                            MAX(\"sales\".\"orders.revenue\") AS \"upper:none:orders.revenue:qk\"\n\
                            FROM \"public\".\"sales\" \"sales\"",
                expected_code: "0A000",
                expected_message: "metric \"orders.revenue\" of semantic view \"sales\" can be read only through SUM, grouped by the view's dimensions; the range of its values, through MIN or MAX, is not available yet",
            },
            DevRefusalTestCase {
                description: "MAX of a ratio metric",
                statement: "SELECT \"orders.channel\", MAX(\"orders.average_order_value\") FROM sales GROUP BY 1",
                expected_code: "0A000",
                expected_message: "metric \"orders.average_order_value\" of semantic view \"sales\" can be read only through SUM, grouped by the view's dimensions; the range of its values, through MIN or MAX, is not available yet",
            },
            DevRefusalTestCase {
                description: "MAX of a min metric",
                statement: "SELECT MAX(\"orders.smallest_order\") FROM order_sizes",
                expected_code: "0A000",
                expected_message: "metric \"orders.smallest_order\" of semantic view \"order_sizes\" can be read only through SUM or MIN, grouped by the view's dimensions",
            },
            DevRefusalTestCase {
                description: "MIN of a max metric",
                statement: "SELECT MIN(\"orders.largest_order\") FROM order_sizes",
                expected_code: "0A000",
                expected_message: "metric \"orders.largest_order\" of semantic view \"order_sizes\" can be read only through SUM or MAX, grouped by the view's dimensions",
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .simple_query(test_case.statement)
                .await
                .err()
                .unwrap_or_else(|| panic!("{}: refused", test_case.description));
            let database_error = error.as_db_error().expect("a server error");
            let reason: &str = database_error
                .message()
                .rsplit("caused by\n")
                .next()
                .unwrap_or_default();
            assert_eq!(
                (database_error.code().code(), reason),
                (test_case.expected_code, test_case.expected_message),
                "{}",
                test_case.description
            );
        }
    });
}
