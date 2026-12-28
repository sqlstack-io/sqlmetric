//! `sqlmetric dev`'s aggregates of a semantic view's metrics: `SUM` of any metric, `MIN` of a `min` metric and `MAX` of a `max` metric return the metric, and on a view of one model `MIN` and `MAX` of a metric with a value on each row read the range of those values, checked row for row against DuckDB over the warehouse's own tables; any other aggregate of a metric is refused, naming the ones it takes.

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
                description: "MAX of a min metric, MIN of a max metric and MIN and MAX of a sum metric read the range of the metric's values on the view's rows, each order's value where the metric's own filter keeps it",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, MAX(\"orders.smallest_order\") AS largest, \
                      MIN(\"orders.largest_order\") AS smallest, MIN(\"orders.revenue\") AS least_revenue, \
                      MAX(\"orders.revenue\") AS most_revenue FROM order_sizes GROUP BY 1",
                expected_sql: "SELECT channel, max(net_amount) AS largest, min(net_amount) AS smallest, \
                               min(net_amount) AS least_revenue, max(net_amount) AS most_revenue {orders} GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "a WHERE on a metric of a view of one model with no metric counting its rows keeps the rows whose value it holds for",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, SUM(\"orders.revenue\") AS revenue, MIN(\"orders.smallest_order\") AS smallest \
                      FROM order_sizes WHERE \"orders.revenue\" > 800 GROUP BY 1",
                expected_sql: "SELECT channel, sum(net_amount) AS revenue, min(net_amount) AS smallest {orders} AND net_amount > 800 GROUP BY 1",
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
                description: "MAX of a ratio metric, which has no value on a row",
                statement: "SELECT \"orders.channel\", MAX(\"orders.average_order_value\") FROM sales GROUP BY 1",
                expected_code: "0A000",
                expected_message: "metric \"orders.average_order_value\" of semantic view \"sales\" can be read only through SUM, grouped by the view's dimensions; it has no value on each of the view's rows, so MIN and MAX read no range of it",
            },
            DevRefusalTestCase {
                description: "MIN of a sum metric of a view whose metrics read two models, which has no rows of one model",
                statement: "SELECT MIN(\"orders.revenue\") FROM finance",
                expected_code: "0A000",
                expected_message: "metric \"orders.revenue\" of semantic view \"finance\" can be read only through SUM, grouped by the view's dimensions; MIN and MAX read the range of a metric's values only on a view whose metrics read one model",
            },
            DevRefusalTestCase {
                description: "MIN of the distinct values of a sum metric, named as the view names it",
                statement: "SELECT MIN(DISTINCT \"orders.revenue\") FROM order_sizes",
                expected_code: "0A000",
                expected_message: "metric \"orders.revenue\" of semantic view \"order_sizes\" can be read only through SUM, MIN or MAX, grouped by the view's dimensions",
            },
            DevRefusalTestCase {
                description: "a WHERE on a metric through a function the filter text lacks names the text's grammar, not the metric",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE coalesce(\"orders.revenue\", 0) = 0",
                expected_code: "0A000",
                expected_message: "a WHERE condition on semantic view \"sales\" takes its dimensions, its metrics with a value on each row, constants, comparisons, +, -, *, AND, OR, NOT, IN, LIKE, IS NULL and casts; this one takes more",
            },
            DevRefusalTestCase {
                description: "AVG of a sum metric, which would re-aggregate it",
                statement: "SELECT AVG(\"orders.revenue\") FROM order_sizes",
                expected_code: "0A000",
                expected_message: "metric \"orders.revenue\" of semantic view \"order_sizes\" can be read only through SUM, MIN or MAX, grouped by the view's dimensions",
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
