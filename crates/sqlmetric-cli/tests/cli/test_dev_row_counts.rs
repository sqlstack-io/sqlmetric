//! `sqlmetric dev`'s counts of a semantic view's rows: `COUNT(*)`, and the `COUNT(1)` and `SUM(1)` BI tools send for it, checked row for row against DuckDB over the warehouse's own tables.

use crate::helpers::{
    block_on, csv_differences, dev_client, dev_csv, dev_server, native_shop_warehouse, shop_root,
    warehouse_csv,
};
use crate::test_types::DevWarehouseParityTestCase;

#[test]
fn given_count_star_over_a_view_when_asked_over_dev_then_it_counts_the_rows_the_view_keeps() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let orders: &str = "FROM marts.fct_orders o JOIN marts.dim_customers c USING (customer_id) \
                            WHERE NOT c.is_employee";
        let test_cases = [
            DevWarehouseParityTestCase {
                description: "COUNT(*) counts the orders the view's default filter keeps, cancelled ones too, while the order count beside it leaves those out",
                dev_arguments: &[],
                sql: "SELECT COUNT(*) AS n, SUM(\"orders.order_count\") AS orders FROM sales",
                expected_sql: "SELECT count(*) AS n, count(*) FILTER (WHERE status <> 'cancelled') AS orders {orders}",
            },
            DevWarehouseParityTestCase {
                description: "COUNT(*) by a dimension its count's own filter would drop, filtered in WHERE and HAVING",
                dev_arguments: &[],
                sql: "SELECT \"orders.status\" AS status, COUNT(*) AS n FROM sales \
                      WHERE \"orders.channel\" = 'web' GROUP BY 1 HAVING COUNT(*) > 50",
                expected_sql: "SELECT status, count(*) AS n {orders} AND channel = 'web' GROUP BY 1 HAVING count(*) > 50",
            },
            DevWarehouseParityTestCase {
                description: "COUNT(*) under rls counts the caller's rows, by a dimension",
                dev_arguments: &["--context", "region=DACH"],
                sql: "SELECT \"orders.channel\" AS channel, COUNT(*) AS n FROM regional_sales GROUP BY 1",
                expected_sql: "SELECT channel, count(*) AS n FROM marts.fct_orders o \
                               JOIN marts.dim_customers c USING (customer_id) JOIN marts.dim_regions r USING (region_id) \
                               WHERE r.region_name = 'DACH' GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "COUNT(*) over a subquery projecting the view's columns, as BI tools wrap a table, filtered inside it",
                dev_arguments: &[],
                sql: "SELECT c AS channel, COUNT(*) AS n \
                      FROM (SELECT \"orders.revenue\" AS r, \"orders.channel\" AS c FROM sales WHERE \"orders.channel\" = 'web') t GROUP BY c",
                expected_sql: "SELECT channel, count(*) AS n {orders} AND channel = 'web' GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "COUNT(*) of a view whose count has no filter of its own counts its rows by a dimension",
                dev_arguments: &[],
                sql: "SELECT \"products.category\" AS category, COUNT(*) AS n FROM merchandising GROUP BY 1",
                expected_sql: "SELECT p.category, count(*) AS n FROM marts.fct_order_items i \
                               JOIN marts.dim_products p USING (product_id) GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "Tableau's count of a table's records, SUM(1) kept by HAVING COUNT(1) > 0, filtered",
                dev_arguments: &[],
                sql: "SELECT SUM(1) AS n FROM sales WHERE \"orders.channel\" = 'web' HAVING (COUNT(1) > 0)",
                expected_sql: "SELECT count(*) AS n {orders} AND channel = 'web' HAVING count(*) > 0",
            },
            DevWarehouseParityTestCase {
                description: "SUM(1), COUNT(1) and COUNT of a text constant over no rows are NULL, 0 and 0",
                dev_arguments: &[],
                sql: "SELECT SUM(1) AS s, COUNT(1) AS c, COUNT('x') AS x FROM sales WHERE \"orders.channel\" = 'none'",
                expected_sql: "SELECT sum(1) AS s, count(1) AS c, count('x') AS x {orders} AND channel = 'none'",
            },
            DevWarehouseParityTestCase {
                description: "HAVING COUNT(1) > 0 over no rows keeps no group",
                dev_arguments: &[],
                sql: "SELECT SUM(1) AS n FROM sales WHERE \"orders.channel\" = 'none' HAVING (COUNT(1) > 0)",
                expected_sql: "SELECT sum(1) AS n {orders} AND channel = 'none' HAVING count(1) > 0",
            },
        ];
        for test_case in test_cases {
            let server = dev_server((&shop_root(), warehouse.path()), test_case.dev_arguments);
            let client = dev_client(&server).await;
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
