//! `sqlmetric dev`: the semantic views over the Postgres wire protocol, through a real Postgres driver.

use crate::helpers::{
    block_on, dev_client, dev_output, dev_server, edited, mismatched, native_shop_warehouse,
    project, shop_root, shop_warehouse, sqlmetric,
};
use crate::test_types::{
    DevColumnsTestCase, DevFailureTestCase, DevListingTestCase, DevRefusalTestCase, ProjectSource,
    ShopEdit,
};

/// The message every refused statement gets.
const REFUSED: &str =
    "sqlmetric dev answers only queries over semantic views; this statement is refused";

/// The shared `datafusion.execution.batch_size` setting.
const BATCH_SIZE: &str = "SELECT value FROM information_schema.df_settings \
                          WHERE name = 'datafusion.execution.batch_size'";

#[test]
fn given_the_shop_when_serving_dev_then_only_its_semantic_views_are_listed() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            DevListingTestCase {
                description: "a view whose rls reads a context key not given is left out, and named",
                arguments: &[],
                expected_tables: &["finance", "merchandising", "sales", "web_funnel"],
                expected_stdout: "with 4 semantic views, without signing anyone in: finance, merchandising, sales, web_funnel\n",
                expected_stderr: &[
                    "warning: left out view regional_sales: error[SM014]: view \"regional_sales\" reads \"region\" from the caller context, which does not hold it",
                ],
            },
            DevListingTestCase {
                description: "with the key in the context, the rls view is listed too",
                arguments: &["--context", "region=DACH"],
                expected_tables: &[
                    "finance",
                    "merchandising",
                    "regional_sales",
                    "sales",
                    "web_funnel",
                ],
                expected_stdout: "with 5 semantic views, without signing anyone in: finance, merchandising, regional_sales, sales, web_funnel\n",
                expected_stderr: &[],
            },
        ];
        for test_case in test_cases {
            let server = dev_server((&shop_root(), warehouse.path()), test_case.arguments);
            let client = dev_client(&server).await;
            let tables: Vec<String> = client
                .query(
                    "SELECT table_schema, table_name FROM information_schema.tables \
                     WHERE table_schema NOT IN ('pg_catalog', 'information_schema') ORDER BY table_name",
                    &[],
                )
                .await
                .expect("list tables")
                .iter()
                .map(|row| format!("{}.{}", row.get::<_, String>(0), row.get::<_, String>(1)))
                .collect();
            let expected: Vec<String> = test_case
                .expected_tables
                .iter()
                .map(|table| format!("public.{table}"))
                .collect();
            assert_eq!(tables, expected, "{}", test_case.description);
            drop(client);
            let port: u16 = server.port;
            let (stdout, stderr) = dev_output(server);
            assert_eq!(
                stdout,
                format!("Starting on 127.0.0.1:{port} {}", test_case.expected_stdout),
                "{}",
                test_case.description
            );
            assert_eq!(
                mismatched(&stderr, test_case.expected_stderr, true),
                Vec::<String>::new(),
                "{}: {stderr}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_target_dev_cannot_serve_when_starting_then_it_fails_naming_each_view() {
    let test_cases = [DevFailureTestCase {
        description: "the MetricFlow layout keeps the marts under main_marts, so no view's relations exist",
        warehouse: shop_warehouse,
        arguments: &["--port=1"],
        expected_code: 5,
        expected_stdout: "",
        expected_stderr: &[
            "warning: left out view finance: metric ",
            "warning: left out view merchandising: metric ",
            "warning: left out view sales: metric orders.revenue: ",
            "warning: left out view web_funnel: metric ",
            "warning: left out view regional_sales: error[SM014]",
            "error: the project has no semantic view that can be served",
        ],
    }];
    for test_case in test_cases {
        let warehouse = (test_case.warehouse)();
        let target: String = format!(
            "--target={}",
            warehouse.path().join("shop.duckdb").display()
        );
        let arguments: Vec<&str> = ["dev", target.as_str()]
            .into_iter()
            .chain(test_case.arguments.iter().copied())
            .collect();
        let (code, stdout, stderr) = sqlmetric(&shop_root(), &arguments);
        assert_eq!(
            (code, stdout.as_str()),
            (test_case.expected_code, test_case.expected_stdout),
            "{}: {stderr}",
            test_case.description
        );
        assert_eq!(
            mismatched(&stderr, test_case.expected_stderr, true),
            Vec::<String>::new(),
            "{}: {stderr}",
            test_case.description
        );
    }
}

#[test]
fn given_a_view_when_describing_it_over_dev_then_its_columns_carry_the_warehouse_types() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            DevColumnsTestCase {
                description: "metric time at each grain, then dimensions, then metrics, typed as the warehouse returns them",
                source: ProjectSource {
                    edits: Vec::new(),
                    removed: Vec::new(),
                },
                view: "sales",
                expected_columns: &[
                    "metric_time__day timestamp without time zone",
                    "metric_time__week timestamp without time zone",
                    "metric_time__month timestamp without time zone",
                    "metric_time__quarter timestamp without time zone",
                    "metric_time__year timestamp without time zone",
                    "orders.channel text",
                    "orders.status text",
                    "customer__region__region_name text",
                    "customer__plan_tier text",
                    "ship_to__country text",
                    "stores.store_format text",
                    "orders.revenue numeric",
                    "orders.order_count bigint",
                    "orders.average_order_value double precision",
                    "orders.revenue_yoy_growth double precision",
                    "orders.average_daily_revenue double precision",
                    "channel_share double precision",
                    "share_of_total_revenue double precision",
                ],
            },
            DevColumnsTestCase {
                description: "a view whose metrics are all time-shifted keeps its dimensions, typed by metric time",
                source: edited(ShopEdit {
                    file: "semantic/views.toml",
                    from: "[semantic_view.finance]",
                    to: "[semantic_view.trend]\nmetrics = [\"orders.revenue_last_year\"]\n\
                         dimensions = [\"metric_time\", \"orders.channel\"]\n\n[semantic_view.finance]",
                }),
                view: "trend",
                expected_columns: &[
                    "metric_time__day timestamp without time zone",
                    "metric_time__week timestamp without time zone",
                    "metric_time__month timestamp without time zone",
                    "metric_time__quarter timestamp without time zone",
                    "metric_time__year timestamp without time zone",
                    "orders.channel text",
                    "orders.revenue_last_year numeric",
                ],
            },
        ];
        for test_case in test_cases {
            let directory = project(&test_case.source);
            let server = dev_server((directory.path(), warehouse.path()), &[]);
            let client = dev_client(&server).await;
            let columns: Vec<String> = client
                .query(
                    "SELECT a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod) \
                     FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON a.attrelid = c.oid \
                     WHERE c.relname = $1 AND a.attnum > 0 ORDER BY a.attnum",
                    &[&test_case.view],
                )
                .await
                .expect("describe the view")
                .iter()
                .map(|row| format!("{} {}", row.get::<_, String>(0), row.get::<_, String>(1)))
                .collect();
            assert_eq!(
                columns, test_case.expected_columns,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_statement_other_than_a_query_when_sent_to_dev_then_it_is_refused() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "an external table would read a file on the server",
                statement: "CREATE EXTERNAL TABLE leak (line VARCHAR) STORED AS TEXTFILE LOCATION '/etc/hostname'",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "a table built from a query would sit beside the views",
                statement: "CREATE TABLE copied AS SELECT 1",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "SELECT INTO would create a table every client sees",
                statement: "SELECT 1 AS x INTO copied",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "a cursor's query may not create a table either",
                statement: "BEGIN; DECLARE rows CURSOR FOR SELECT 1 AS x INTO copied",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "COPY would write a file on the server",
                statement: "COPY (SELECT 1) TO '/tmp/sqlmetric-dev-copy.csv'",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "a view's rows are not answered yet",
                statement: "SELECT * FROM sales",
                expected_code: "XX000",
                expected_message: "Error during planning: sqlmetric dev lists semantic view \"sales\" and its columns, but does not answer queries on it yet",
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
        let before: String = client
            .query_one(BATCH_SIZE, &[])
            .await
            .expect("read")
            .get(0);
        client
            .simple_query("SET datafusion.execution.batch_size = 1")
            .await
            .expect("SET is answered");
        let after: String = client
            .query_one(BATCH_SIZE, &[])
            .await
            .expect("read")
            .get(0);
        assert_eq!(
            after, before,
            "a SET outside the connection's own settings leaves DataFusion's shared settings alone"
        );
    });
}

#[test]
fn given_a_statement_other_than_a_query_when_prepared_on_dev_then_it_is_refused() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "the extended protocol refuses an external table at parse time",
                statement: "CREATE EXTERNAL TABLE leak (line VARCHAR) STORED AS TEXTFILE LOCATION '/etc/hostname'",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "SELECT INTO is refused over the extended protocol too",
                statement: "SELECT 1 AS x INTO copied",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .prepare(test_case.statement)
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
        let before: String = client
            .query_one(BATCH_SIZE, &[])
            .await
            .expect("read")
            .get(0);
        client
            .execute("SET datafusion.execution.batch_size = 2", &[])
            .await
            .expect("SET is answered over the extended protocol");
        let after: String = client
            .query_one(BATCH_SIZE, &[])
            .await
            .expect("read")
            .get(0);
        assert_eq!(
            after, before,
            "a prepared SET outside the connection's own settings leaves DataFusion's shared settings alone"
        );
    });
}
