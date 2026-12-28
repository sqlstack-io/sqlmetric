//! `sqlmetric dev`'s reads of a semantic view's rows one by one, as a BI tool's table preview sends them: each row of the view's one model, with the value each metric has on it, checked row for row against DuckDB over the warehouse's own tables, adding up to the grouped metrics, and refused past the 100,000 rows dev returns; and a `WHERE` on such a value, which keeps the rows it holds for, whether the query reads them one by one or groups them.

use crate::helpers::{
    block_on, csv_differences, dev_client, dev_csv, dev_server, edited, native_shop_warehouse,
    order_rows_project, project, repeated_orders_warehouse, shop_root, warehouse_csv,
};
use crate::test_types::{DevRefusalTestCase, DevWarehouseParityTestCase, ShopEdit};

#[test]
fn given_a_view_of_one_model_when_its_rows_are_read_over_dev_then_each_matches_the_warehouse_and_they_add_up()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let project = order_rows_project(Vec::new());
        let server = dev_server((project.path(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let orders: &str = "FROM marts.fct_orders o JOIN marts.dim_customers c USING (customer_id) \
                            WHERE NOT c.is_employee";
        let sums: &str = "SELECT sum(net_amount) FILTER (WHERE status <> 'cancelled') AS revenue, \
                          count(*) FILTER (WHERE status <> 'cancelled') AS orders, \
                          count(*) FILTER (WHERE status <> 'cancelled') AS kept, count(*) AS placed {orders}";
        let test_cases = [
            DevWarehouseParityTestCase {
                description: "each order the view's default filter keeps is a row: a sum and an average read the order's value and a count reads 1 where the metric's own filter keeps the order, NULL where it drops it, and a ratio reads NULL",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, \"orders.status\" AS status, \"orders.revenue\" AS revenue, \
                      \"orders.order_count\" AS orders, \"orders.kept_orders\" AS kept, \"orders.placed_orders\" AS placed, \
                      \"orders.mean_order\" AS mean, \"orders.average_order_value\" AS ratio FROM order_rows",
                expected_sql: "SELECT channel, status, \
                               CASE WHEN status <> 'cancelled' THEN net_amount END AS revenue, \
                               CASE WHEN status <> 'cancelled' THEN 1 END AS orders, \
                               CASE WHEN status <> 'cancelled' THEN 1 END AS kept, 1 AS placed, \
                               CASE WHEN status <> 'cancelled' THEN net_amount END AS mean, NULL AS ratio {orders}",
            },
            DevWarehouseParityTestCase {
                description: "SUM over the rows, which a LIMIT keeps from being read as the view's own metrics, adds up to each sum and count metric, filtered ones too",
                dev_arguments: &[],
                sql: "SELECT SUM(r) AS revenue, SUM(o) AS orders, SUM(k) AS kept, SUM(p) AS placed \
                      FROM (SELECT \"orders.revenue\" AS r, \"orders.order_count\" AS o, \"orders.kept_orders\" AS k, \
                      \"orders.placed_orders\" AS p FROM order_rows LIMIT 100000) t",
                expected_sql: sums,
            },
            DevWarehouseParityTestCase {
                description: "an aggregate over the rows of a subquery the view's metrics cannot be read through reads each row's value: AVG of an average metric is the metric, to the 6 places its float sum keeps whatever order it adds in, and SUM of a ratio is NULL, since no row has a value of it",
                dev_arguments: &[],
                sql: "SELECT round(AVG(m)::numeric, 6) AS mean, SUM(a) AS ratio \
                      FROM (SELECT \"orders.mean_order\" AS m, \"orders.average_order_value\" AS a FROM order_rows OFFSET 0) t",
                expected_sql: "SELECT round(avg(net_amount) FILTER (WHERE status <> 'cancelled'), 6) AS mean, NULL AS ratio {orders}",
            },
            DevWarehouseParityTestCase {
                description: "the grouped metrics the rows add up to",
                dev_arguments: &[],
                sql: "SELECT SUM(\"orders.revenue\") AS revenue, SUM(\"orders.order_count\") AS orders, \
                      SUM(\"orders.kept_orders\") AS kept, SUM(\"orders.placed_orders\") AS placed FROM order_rows",
                expected_sql: sums,
            },
            DevWarehouseParityTestCase {
                description: "a WHERE on a dimension keeps the rows it holds for",
                dev_arguments: &[],
                sql: "SELECT \"orders.status\" AS status, \"orders.revenue\" AS revenue FROM order_rows \
                      WHERE \"orders.channel\" = 'store' AND \"orders.status\" IN ('cancelled', 'completed')",
                expected_sql: "SELECT status, CASE WHEN status <> 'cancelled' THEN net_amount END AS revenue {orders} \
                               AND channel = 'store' AND status IN ('cancelled', 'completed')",
            },
            DevWarehouseParityTestCase {
                description: "a WHERE on a sum metric keeps the rows whose value it holds for before the metrics are computed, as Tableau's range filter sends it: each count and the ratio count only those orders",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, SUM(\"orders.revenue\") AS revenue, SUM(\"orders.order_count\") AS orders, \
                      SUM(\"orders.kept_orders\") AS kept, SUM(\"orders.placed_orders\") AS placed, \
                      round(SUM(\"orders.average_order_value\")::numeric, 6) AS ratio FROM order_rows \
                      WHERE ((\"orders.revenue\" >= 100) AND (\"orders.revenue\" <= 300)) GROUP BY 1",
                expected_sql: "SELECT channel, sum(net_amount) AS revenue, count(*) AS orders, count(*) AS kept, \
                               count(*) AS placed, round(sum(net_amount) / count(*), 6) AS ratio {orders} \
                               AND status <> 'cancelled' AND net_amount BETWEEN 100 AND 300 GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "MIN and MAX of a sum metric under a WHERE on it and on a dimension read the range of the values left",
                dev_arguments: &[],
                sql: "SELECT MIN(\"orders.revenue\") AS least, MAX(\"orders.revenue\") AS most FROM order_rows \
                      WHERE \"orders.channel\" = 'web' AND \"orders.revenue\" > 100",
                expected_sql: "SELECT min(net_amount) AS least, max(net_amount) AS most {orders} \
                               AND channel = 'web' AND status <> 'cancelled' AND net_amount > 100",
            },
            DevWarehouseParityTestCase {
                description: "a WHERE on a filtered count being NULL keeps the rows its filter drops, read one by one",
                dev_arguments: &[],
                sql: "SELECT \"orders.status\" AS status, \"orders.placed_orders\" AS placed FROM order_rows \
                      WHERE \"orders.kept_orders\" IS NULL",
                expected_sql: "SELECT status, 1 AS placed {orders} AND status = 'cancelled'",
            },
            DevWarehouseParityTestCase {
                description: "a count of every order under a WHERE on an average metric counts the rows whose value it holds for",
                dev_arguments: &[],
                sql: "SELECT SUM(\"orders.placed_orders\") AS n FROM order_rows WHERE \"orders.mean_order\" > 500",
                expected_sql: "SELECT count(*) AS n {orders} AND status <> 'cancelled' AND net_amount > 500",
            },
            DevWarehouseParityTestCase {
                description: "a LIMIT returns that many rows",
                dev_arguments: &[],
                sql: "SELECT count(*) AS n FROM (SELECT \"orders.channel\" FROM order_rows WHERE \"orders.channel\" = 'web' LIMIT 10) t",
                expected_sql: "SELECT least(count(*), 10) AS n {orders} AND channel = 'web'",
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
fn given_a_view_of_more_rows_than_dev_returns_when_read_one_by_one_then_only_a_limit_within_them_answers()
 {
    block_on(async {
        let warehouse = repeated_orders_warehouse();
        let project = order_rows_project(vec![ShopEdit {
            file: "semantic/sales.toml",
            from: "relation = \"marts.fct_orders\"\n",
            to: "relation = \"marts.fct_orders_repeated\"\n",
        }]);
        let server = dev_server((project.path(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let refused: &str = "semantic view \"order_rows\" has more than 100000 rows to read one by one, the most sqlmetric dev returns; add a LIMIT whose rows and OFFSET come to at most 100000, without ORDER BY, which reads every row first, or select SUM of its metrics grouped by its dimensions";
        let test_cases = [
            DevRefusalTestCase {
                description: "every row of a view of 113,260",
                statement: "SELECT * FROM order_rows",
                expected_code: "54000",
                expected_message: refused,
            },
            DevRefusalTestCase {
                description: "a LIMIT past the rows dev returns",
                statement: "SELECT \"orders.channel\" FROM order_rows LIMIT 100001",
                expected_code: "54000",
                expected_message: refused,
            },
            DevRefusalTestCase {
                description: "a LIMIT whose OFFSET takes it past the rows dev returns",
                statement: "SELECT \"orders.channel\" FROM order_rows LIMIT 5 OFFSET 99999",
                expected_code: "54000",
                expected_message: refused,
            },
            DevRefusalTestCase {
                description: "a LIMIT that fails to compute fails as PostgreSQL fails it, before any row is read",
                statement: "SELECT \"orders.channel\" FROM order_rows LIMIT 1 / 0",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a LIMIT under an ORDER BY, which orders every row first",
                statement: "SELECT \"orders.revenue\" FROM order_rows ORDER BY 1 LIMIT 5",
                expected_code: "54000",
                expected_message: refused,
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .simple_query(test_case.statement)
                .await
                .err()
                .unwrap_or_else(|| panic!("{}: refused", test_case.description));
            let database_error = error.as_db_error().expect("a server error");
            assert_eq!(
                (database_error.code().code(), database_error.message()),
                (test_case.expected_code, test_case.expected_message),
                "{}",
                test_case.description
            );
        }
        assert_eq!(
            dev_csv(
                &client,
                "SELECT count(*) AS n FROM (SELECT \"orders.channel\" FROM order_rows LIMIT 100000) t"
            )
            .await
            .trim(),
            "\"n\"\n\"100000\"",
            "a LIMIT of the rows dev returns answers them"
        );
    });
}

#[test]
fn given_rls_when_a_query_filters_by_a_metric_over_dev_then_rows_it_hides_neither_reach_nor_change_the_answer()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let unrestricted = project(&edited(ShopEdit {
            file: "semantic/views.toml",
            from: "rls = [\"customer__region__region_name = @@CTX:region\"]\n",
            to: "",
        }));
        let orders: &str = "FROM marts.fct_orders o JOIN marts.dim_customers c USING (customer_id) \
                            JOIN marts.dim_regions r USING (region_id) WHERE true";
        let test_cases = [
            DevWarehouseParityTestCase {
                description: "the range of revenue on the caller's rows, which the largest order, an Iberian one at 902.40, lies outside of for DACH",
                dev_arguments: &[],
                sql: "SELECT MIN(\"orders.revenue\") AS least, MAX(\"orders.revenue\") AS most FROM regional_sales",
                expected_sql: "SELECT min(net_amount) AS least, max(net_amount) AS most {orders} {region} \
                               AND status <> 'cancelled'",
            },
            DevWarehouseParityTestCase {
                description: "a WHERE matching only that hidden order's revenue counts no order and no revenue for DACH",
                dev_arguments: &[],
                sql: "SELECT SUM(\"orders.order_count\") AS n, SUM(\"orders.revenue\") AS revenue FROM regional_sales \
                      WHERE \"orders.revenue\" = 902.40",
                expected_sql: "SELECT count(*) AS n, sum(net_amount) AS revenue {orders} {region} \
                               AND status <> 'cancelled' AND net_amount = 902.40",
            },
            DevWarehouseParityTestCase {
                description: "a WHERE on revenue by channel counts only the caller's orders above it",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, SUM(\"orders.order_count\") AS n, SUM(\"orders.revenue\") AS revenue \
                      FROM regional_sales WHERE \"orders.revenue\" >= 700 GROUP BY 1",
                expected_sql: "SELECT channel, count(*) AS n, sum(net_amount) AS revenue {orders} {region} \
                               AND status <> 'cancelled' AND net_amount >= 700 GROUP BY 1",
            },
            DevWarehouseParityTestCase {
                description: "the caller's rows read one by one under a WHERE on revenue",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\" AS channel, \"orders.revenue\" AS revenue FROM regional_sales \
                      WHERE \"orders.revenue\" > 750",
                expected_sql: "SELECT channel, net_amount AS revenue {orders} {region} \
                               AND status <> 'cancelled' AND net_amount > 750",
            },
        ];
        let roles = [
            (
                shop_root(),
                &["--context", "region=DACH"][..],
                "AND r.region_name = 'DACH'",
                "\"n\"\n\"0\"\n",
            ),
            (
                unrestricted.path().to_path_buf(),
                &[][..],
                "",
                "\"n\"\n\"1\"\n",
            ),
        ];
        for (root, arguments, region, expected_hidden_orders) in roles {
            let server = dev_server((&root, warehouse.path()), arguments);
            let client = dev_client(&server).await;
            assert_eq!(
                dev_csv(
                    &client,
                    "SELECT SUM(\"orders.order_count\") AS n FROM regional_sales WHERE \"orders.revenue\" = 902.40"
                )
                .await,
                expected_hidden_orders,
                "orders at the largest revenue the caller sees ({arguments:?})"
            );
            for test_case in &test_cases {
                let served: String = dev_csv(&client, test_case.sql).await;
                assert_eq!(
                    csv_differences(
                        &served,
                        &warehouse_csv(
                            warehouse.path(),
                            &test_case
                                .expected_sql
                                .replace("{orders}", orders)
                                .replace("{region}", region)
                        )
                    ),
                    Vec::<String>::new(),
                    "{} ({arguments:?}):\n{served}",
                    test_case.description
                );
            }
        }
    });
}
