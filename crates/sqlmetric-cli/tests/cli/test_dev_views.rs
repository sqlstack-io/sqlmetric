//! `sqlmetric dev`'s answers to the SQL BI tools wrap around an aggregate over a semantic view (sorting, limits, outer filters, CTEs and UNION ALL), pinned row for row and in order against `sqlmetric query` while the engine takes over the operators around the view.

use crate::helpers::{
    block_on, dev_client, dev_csv, dev_server, native_shop_warehouse, ordered_csv_differences,
    query_csv, shaped_csv, shop_root,
};
use crate::test_types::DevOrderedParityTestCase;

#[test]
fn given_a_bi_tools_sorting_limits_and_set_operations_around_a_view_aggregate_when_asked_over_dev_then_rows_and_order_match_sqlmetric_query()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let target: String = format!(
            "--target={}",
            warehouse.path().join("shop.duckdb").display()
        );
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevOrderedParityTestCase {
                description: "Metabase's top channels and plan tiers by revenue",
                sql: "SELECT \"public\".\"sales\".\"orders.channel\" AS \"orders.channel\", \
                      \"public\".\"sales\".\"customer__plan_tier\" AS \"customer__plan_tier\", \
                      SUM(\"public\".\"sales\".\"orders.revenue\") AS \"orders.revenue\" FROM \"public\".\"sales\" \
                      GROUP BY 1, 2 ORDER BY \"orders.revenue\" DESC, \"orders.channel\" ASC LIMIT 4",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel,customer__plan_tier",
                ],
                expected_shaping: "SELECT * FROM rows ORDER BY \"orders.revenue\" DESC, \"orders.channel\" ASC LIMIT 4",
            },
            DevOrderedParityTestCase {
                description: "Metabase's schema-qualified columns, unaliased, filtered to a list of channels",
                sql: "SELECT \"public\".\"sales\".\"orders.channel\", \
                      SUM(\"public\".\"sales\".\"orders.revenue\") AS \"orders.revenue\" FROM \"public\".\"sales\" \
                      WHERE \"public\".\"sales\".\"orders.channel\" IN ('web', 'store') \
                      AND \"public\".\"sales\".\"customer__plan_tier\" NOT IN ('free') \
                      GROUP BY \"public\".\"sales\".\"orders.channel\" ORDER BY 1",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                    "--where",
                    "customer__plan_tier <> 'free'",
                ],
                expected_shaping: "SELECT * FROM rows ORDER BY 1",
            },
            DevOrderedParityTestCase {
                description: "Superset's time series, newest first, with a row limit and offset",
                sql: "SELECT metric_time__month AS metric_time__month, SUM(\"orders.revenue\") AS \"orders.revenue\" \
                      FROM sales GROUP BY metric_time__month ORDER BY metric_time__month DESC LIMIT 6 OFFSET 2",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "metric_time__month",
                ],
                expected_shaping: "SELECT * FROM rows ORDER BY metric_time__month DESC LIMIT 6 OFFSET 2",
            },
            DevOrderedParityTestCase {
                description: "Tableau's outer filter on an aggregated value, sorted on a dimension",
                sql: "SELECT t.\"orders.channel\", t.\"orders.revenue\" \
                      FROM (SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" FROM sales GROUP BY 1) AS t \
                      WHERE t.\"orders.revenue\" > 50000 ORDER BY 1",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                ],
                expected_shaping: "SELECT * FROM rows WHERE \"orders.revenue\" > 50000 ORDER BY 1",
            },
            DevOrderedParityTestCase {
                description: "a CTE over the view, its top three quarters",
                sql: "WITH m AS (SELECT metric_time__quarter, SUM(\"orders.order_count\") AS \"orders.order_count\" \
                      FROM sales GROUP BY 1) SELECT * FROM m ORDER BY \"orders.order_count\" DESC, 1 LIMIT 3",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.order_count",
                    "--group-by",
                    "metric_time__quarter",
                ],
                expected_shaping: "SELECT * FROM rows ORDER BY \"orders.order_count\" DESC, 1 LIMIT 3",
            },
            DevOrderedParityTestCase {
                description: "a UNION ALL of the same aggregate filtered two ways, sorted on the metric",
                sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" FROM sales \
                      WHERE \"orders.channel\" = 'web' GROUP BY 1 \
                      UNION ALL SELECT \"orders.channel\", SUM(\"orders.revenue\") FROM sales \
                      WHERE \"orders.channel\" = 'store' GROUP BY 1 ORDER BY 2 DESC",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                ],
                expected_shaping: "SELECT * FROM rows WHERE \"orders.channel\" IN ('web', 'store') ORDER BY 2 DESC",
            },
        ];
        for test_case in test_cases {
            let served: String = dev_csv(&client, test_case.sql).await;
            assert_eq!(
                ordered_csv_differences(
                    &served,
                    &shaped_csv(
                        &query_csv(&target, test_case.expected_as_query),
                        test_case.expected_shaping,
                    ),
                ),
                Vec::<String>::new(),
                "{}:\n{served}",
                test_case.description
            );
        }
    });
}
