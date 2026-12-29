//! `sqlmetric dev`: MCP on 127.0.0.1, without signing anyone in, answering as `sqlmetric query --sql` does.

use serde_json::Value;

use crate::helpers::{
    block_on, cached_answers, csv_differences, dev_output, edited, let_target_settle, mcp_answer,
    mcp_query_csv, mismatched, native_shop_warehouse, project, query_csv, shop_root,
    shop_warehouse, sqlmetric,
};
use crate::mcp_helpers::{
    http_answer_with, listed_views, mcp_dev_server, tool_answer, unquoted_first_column,
};
use crate::test_types::{
    DevCacheChangeTestCase, DevCacheContextTestCase, DevContextTestCase, DevFailureTestCase,
    DevOriginTestCase, McpDevColumnsTestCase, McpDevConcurrencyTestCase, McpDevListingTestCase,
    McpDevParityTestCase, McpDevRefusalTestCase, ProjectSource, ShopEdit,
};

/// Why dev refuses an address to listen on.
const ADDRESS_REFUSED: &str = "error: sqlmetric dev needs no sign-in and listens only on 127.0.0.1, at --port; to answer other machines, run sqlmetric serve --http ADDRESS:PORT --tokens FILE, which signs each caller in\n";

/// The start of every refusal of a statement a semantic query does not take, which then shows the accepted form.
const ACCEPTED: &str = "a semantic query takes SELECT, FROM, WHERE and GROUP BY only: SELECT <metrics and dimensions, by name> FROM <view>";

/// Revenue by region and channel over the rls view, which shows each context its own region only.
const BY_REGION: &str = "SELECT customer__region__region_name, orders.channel, orders.revenue \
                         FROM regional_sales GROUP BY 1, 2";

#[test]
fn given_the_shop_when_serving_dev_then_its_views_are_answered_over_mcp() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            McpDevListingTestCase {
                description: "a view whose rls reads a context key not given is left out, and named",
                arguments: &[],
                expected_views: &["finance", "merchandising", "sales", "web_funnel"],
                expected_stdout: "with 4 semantic views, without signing anyone in: finance, merchandising, sales, web_funnel\n",
                expected_stderr: &[
                    "warning: left out view regional_sales: error[SM014]: view \"regional_sales\" reads \"region\" from the caller context, which does not hold it",
                ],
            },
            McpDevListingTestCase {
                description: "with the key in the context, the rls view is listed too",
                arguments: &["--context", "region=DACH"],
                expected_views: &[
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
            let server = mcp_dev_server((&shop_root(), warehouse.path()), test_case.arguments);
            let mut views: Vec<String> = listed_views(server.port, None).await;
            views.sort();
            assert_eq!(views, test_case.expected_views, "{}", test_case.description);
            let port: u16 = server.port;
            let cache: std::path::PathBuf = server.cache_home.path().join("sqlmetric");
            let (stdout, stderr) = dev_output(server);
            assert_eq!(
                stdout,
                format!(
                    "Answering MCP clients at http://127.0.0.1:{port}/mcp {}Caching answers in {}, each until the target's data changes\n",
                    test_case.expected_stdout,
                    cache.display()
                ),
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
fn given_dev_cannot_start_when_starting_then_it_fails_saying_why() {
    let test_cases = [
        DevFailureTestCase {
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
        },
        DevFailureTestCase {
            description: "an address other machines reach",
            warehouse: native_shop_warehouse,
            arguments: &["--host=0.0.0.0"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: &[ADDRESS_REFUSED],
        },
        DevFailureTestCase {
            description: "--listen, which dev never took",
            warehouse: native_shop_warehouse,
            arguments: &["--listen=0.0.0.0:5433"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: &["error: unexpected argument '--listen' found"],
        },
        DevFailureTestCase {
            description: "--log-queries, which only the Postgres wire listener takes",
            warehouse: native_shop_warehouse,
            arguments: &["--log-queries=/tmp/queries.jsonl"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: &["error: --log-queries is not an option of sqlmetric dev\n"],
        },
        DevFailureTestCase {
            description: "a near miss of a hidden flag, which no tip names",
            warehouse: native_shop_warehouse,
            arguments: &["--log"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: &["error: unexpected argument '--log' found\n\nUsage: sqlmetric dev"],
        },
        DevFailureTestCase {
            description: "even a loopback address, which --port already chooses",
            warehouse: native_shop_warehouse,
            arguments: &["--http=127.0.0.1:8080"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: &[ADDRESS_REFUSED],
        },
    ];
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
fn given_a_request_naming_another_host_or_origin_when_sent_to_dev_then_it_is_refused() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = mcp_dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
        let port: u16 = server.port;
        let test_cases = [
            DevOriginTestCase {
                description: "127.0.0.1 with its port",
                host: Some("127.0.0.1:{port}"),
                origin: None,
                expected_status: 200,
            },
            DevOriginTestCase {
                description: "localhost without a port, in capitals",
                host: Some("LOCALHOST"),
                origin: None,
                expected_status: 200,
            },
            DevOriginTestCase {
                description: "IPv6 loopback, from a page on this machine",
                host: Some("[::1]:{port}"),
                origin: Some("http://localhost:3000"),
                expected_status: 200,
            },
            DevOriginTestCase {
                description: "a name another machine's DNS points here",
                host: Some("metrics.attacker.example"),
                origin: None,
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "a name that starts like a loopback one",
                host: Some("127.0.0.1.attacker.example:{port}"),
                origin: None,
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "a page another site serves, sending a loopback Host",
                host: Some("127.0.0.1:{port}"),
                origin: Some("https://attacker.example"),
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "an Origin whose host only starts like localhost",
                host: Some("localhost:{port}"),
                origin: Some("http://localhost.attacker.example"),
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "a sandboxed page's null Origin",
                host: Some("localhost:{port}"),
                origin: Some("null"),
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "both foreign at once",
                host: Some("metrics.attacker.example"),
                origin: Some("https://attacker.example"),
                expected_status: 403,
            },
            DevOriginTestCase {
                description: "no Host at all",
                host: None,
                origin: None,
                expected_status: 403,
            },
        ];
        let body: String =
            serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {}})
                .to_string();
        for test_case in test_cases {
            let host: String = test_case.host.map_or_else(String::new, |host| {
                format!("Host: {}\r\n", host.replace("{port}", &port.to_string()))
            });
            let origin: String = test_case
                .origin
                .map_or_else(String::new, |origin| format!("Origin: {origin}\r\n"));
            let (status, _, answer) =
                http_answer_with(port, ("POST", "/mcp"), &[&host, &origin], &body).await;
            let listed: bool = answer.contains("\"query_metrics\"");
            assert_eq!(
                (status, listed),
                (test_case.expected_status, test_case.expected_status == 200),
                "{}: only a request from this machine is answered, and a refused one lists no tool: {answer}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_view_when_describing_it_over_dev_then_its_columns_carry_the_warehouse_types() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            McpDevColumnsTestCase {
                description: "metric time at each grain, then dimensions, then metrics, typed as the warehouse returns them",
                source: ProjectSource {
                    edits: Vec::new(),
                    removed: Vec::new(),
                },
                view: "sales",
                expected_columns: &[
                    "metric_time__day timestamp",
                    "metric_time__week timestamp",
                    "metric_time__month timestamp",
                    "metric_time__quarter timestamp",
                    "metric_time__year timestamp",
                    "orders.channel text",
                    "orders.status text",
                    "customer__region__region_name text",
                    "customer__plan_tier text",
                    "ship_to__country text",
                    "stores.store_format text",
                    "orders.revenue numeric",
                    "orders.order_count int8",
                    "orders.average_order_value float8",
                    "orders.revenue_yoy_growth float8",
                    "orders.average_daily_revenue float8",
                    "channel_share float8",
                    "share_of_total_revenue float8",
                ],
            },
            McpDevColumnsTestCase {
                description: "a view whose metrics are all time-shifted keeps its dimensions, typed by metric time",
                source: edited(ShopEdit {
                    file: "semantic/views.toml",
                    from: "[semantic_view.finance]",
                    to: "[semantic_view.trend]\nmetrics = [\"orders.revenue_last_year\"]\n\
                         dimensions = [\"metric_time\", \"orders.channel\"]\n\n[semantic_view.finance]",
                }),
                view: "trend",
                expected_columns: &[
                    "metric_time__day timestamp",
                    "metric_time__week timestamp",
                    "metric_time__month timestamp",
                    "metric_time__quarter timestamp",
                    "metric_time__year timestamp",
                    "orders.channel text",
                    "orders.revenue_last_year numeric",
                ],
            },
        ];
        for test_case in test_cases {
            let directory = project(&test_case.source);
            let server = mcp_dev_server((directory.path(), warehouse.path()), &[]);
            let (_, answer) = mcp_answer(
                server.port,
                None,
                (
                    "tools/call",
                    serde_json::json!({"name": "describe_view", "arguments": {"view": test_case.view}}),
                ),
            )
            .await;
            let described: &Value = &answer["result"]["structuredContent"];
            let columns: Vec<String> = ["dimensions", "metrics"]
                .iter()
                .flat_map(|kind| described[kind].as_array().cloned().unwrap_or_default())
                .map(|column| {
                    format!(
                        "{} {}",
                        column["name"].as_str().unwrap_or_default(),
                        column["type"].as_str().unwrap_or_default()
                    )
                })
                .collect();
            assert_eq!(
                columns, test_case.expected_columns,
                "{}: {answer}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_semantic_sql_when_asked_over_dev_then_rows_match_sqlmetric_query() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let target: String = format!(
            "--target={}",
            warehouse.path().join("shop.duckdb").display()
        );
        let test_cases = [
            McpDevParityTestCase {
                description: "a metric by a dimension, named without quotes",
                context: &[],
                sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1",
                expected_differences: &[],
            },
            McpDevParityTestCase {
                description: "quoted names, a ratio and a time grain, filtered by a date",
                context: &[],
                sql: "SELECT metric_time__month, \"orders.channel\", \"orders.average_order_value\" \
                      FROM sales WHERE metric_time__month >= DATE '2024-03-01' GROUP BY ALL",
                expected_differences: &[],
            },
            McpDevParityTestCase {
                description: "metrics alone, with no GROUP BY",
                context: &[],
                sql: "SELECT orders.revenue, orders.order_count FROM sales",
                expected_differences: &[],
            },
            McpDevParityTestCase {
                description: "a filter on a dimension not selected, with IN and LIKE",
                context: &[],
                sql: "SELECT orders.status, orders.order_count FROM sales \
                      WHERE orders.channel IN ('web') AND customer__plan_tier LIKE '%o%' GROUP BY 1",
                expected_differences: &[],
            },
            McpDevParityTestCase {
                description: "the rls view, read with the context dev was started with",
                context: &["--context", "region=Nordics"],
                sql: BY_REGION,
                expected_differences: &[],
            },
        ];
        for test_case in test_cases {
            let mut arguments: Vec<&str> = test_case.context.to_vec();
            arguments.push("--no-cache");
            let server = mcp_dev_server((&shop_root(), warehouse.path()), &arguments);
            let over_mcp: String = mcp_query_csv(server.port, None, test_case.sql).await;
            let as_query: Vec<&str> = ["--sql", test_case.sql]
                .into_iter()
                .chain(test_case.context.iter().copied())
                .collect();
            let expected: String = query_csv(&target, &as_query);
            assert_eq!(
                (
                    over_mcp.lines().count(),
                    csv_differences(&over_mcp, &expected)
                ),
                (
                    expected.lines().count(),
                    test_case
                        .expected_differences
                        .iter()
                        .map(|difference| (*difference).to_owned())
                        .collect::<Vec<String>>()
                ),
                "{}: MCP answers the rows sqlmetric query --sql answers\nMCP:\n{over_mcp}\nquery:\n{expected}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_context_when_dev_starts_then_every_tool_reads_the_views_as_that_context() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            DevContextTestCase {
                description: "DACH reads only DACH rows of the rls view",
                context: &["--context", "region=DACH"],
                expected_regions: &["DACH"],
                expected_rls_view: true,
            },
            DevContextTestCase {
                description: "Nordics reads only Nordics rows of the same view",
                context: &["--context", "region=Nordics"],
                expected_regions: &["Nordics"],
                expected_rls_view: true,
            },
            DevContextTestCase {
                description: "without the key, no tool reads the view at all",
                context: &[],
                expected_regions: &[],
                expected_rls_view: false,
            },
        ];
        for test_case in test_cases {
            let mut arguments: Vec<&str> = test_case.context.to_vec();
            arguments.push("--no-cache");
            let server = mcp_dev_server((&shop_root(), warehouse.path()), &arguments);
            let rows: String = mcp_query_csv(server.port, None, BY_REGION).await;
            let missing: String = mcp_query_csv(
                server.port,
                None,
                &BY_REGION.replace("regional_sales", "no_such_view"),
            )
            .await;
            assert_eq!(
                rows == missing.replace("no_such_view", "regional_sales"),
                !test_case.expected_rls_view,
                "{}: query_metrics answers a hidden view as it answers a view that does not exist\nhidden: {rows}\nmissing: {missing}",
                test_case.description
            );
            let regions: Vec<String> = unquoted_first_column(&rows);
            let searched: bool = listed_views(server.port, None)
                .await
                .contains(&"regional_sales".to_owned());
            let (described, refused) = tool_answer(
                server.port,
                None,
                (
                    "describe_view",
                    serde_json::json!({"view": "regional_sales"}),
                ),
            )
            .await;
            assert_eq!(
                (
                    regions,
                    searched,
                    !refused && described.contains("orders.revenue"),
                    rows.lines().count() > 1,
                ),
                (
                    test_case
                        .expected_regions
                        .iter()
                        .map(|region| (*region).to_owned())
                        .collect::<Vec<String>>(),
                    test_case.expected_rls_view,
                    test_case.expected_rls_view,
                    test_case.expected_rls_view,
                ),
                "{}: query_metrics, search_metrics and describe_view each read the view only with the context's region\nrows: {rows}\ndescribed: {described}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_shape_a_semantic_query_does_not_take_when_asked_over_dev_then_it_is_refused_naming_the_part()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = mcp_dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
        let test_cases = [
            McpDevRefusalTestCase {
                description: "SUM over a quoted metric, as a BI tool writes it",
                sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") FROM sales GROUP BY 1",
                expected_part: "select metrics and dimensions by name",
            },
            McpDevRefusalTestCase {
                description: "a join of two views",
                sql: "SELECT orders.revenue FROM sales JOIN finance ON true",
                expected_part: "a join is not supported yet",
            },
            McpDevRefusalTestCase {
                description: "HAVING",
                sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1 HAVING orders.revenue > 0",
                expected_part: "HAVING is not supported yet",
            },
            McpDevRefusalTestCase {
                description: "ORDER BY",
                sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1 ORDER BY 2 DESC",
                expected_part: "ORDER BY is not supported yet",
            },
            McpDevRefusalTestCase {
                description: "LIMIT",
                sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1 LIMIT 1",
                expected_part: "LIMIT is not supported yet",
            },
            McpDevRefusalTestCase {
                description: "OFFSET, named as itself",
                sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1 OFFSET 1",
                expected_part: "OFFSET is not supported yet",
            },
            McpDevRefusalTestCase {
                description: "text that does not parse",
                sql: "SELEC orders.revenue FROM sales",
                expected_part: "",
            },
        ];
        for test_case in test_cases {
            let (text, refused) = tool_answer(
                server.port,
                None,
                ("query_metrics", serde_json::json!({"sql": test_case.sql})),
            )
            .await;
            assert_eq!(
                (
                    refused,
                    text.contains(test_case.expected_part),
                    text.contains(ACCEPTED),
                    text.contains("\"rows\""),
                ),
                (true, true, true, false),
                "{}: refused, naming the part and showing the accepted form, with no rows: {text}",
                test_case.description
            );
        }
        let (refusal, _) = tool_answer(
            server.port,
            None,
            (
                "query_metrics",
                serde_json::json!({"sql": "SELECT orders.revenue FROM sales OFFSET 1"}),
            ),
        )
        .await;
        let example: &str = refusal
            .split_once("such as ")
            .map_or("", |(_, example)| example.trim_end());
        let rows: String = mcp_query_csv(server.port, None, example).await;
        assert!(
            rows.starts_with("\"order__channel\",\"orders.revenue\"\n\"web\","),
            "the accepted form's example runs on the shop: {example}\n{rows}"
        );
        let (unknown, refused) = tool_answer(
            server.port,
            None,
            (
                "query_metrics",
                serde_json::json!({"sql": "SELECT order__channel, revenue FROM sales GROUP BY 1"}),
            ),
        )
        .await;
        assert!(
            refused && unknown.contains("revenue is no metric or dimension of view sales"),
            "an unknown metric is refused by its name, not as a GROUP BY problem: {unknown}"
        );
    });
}

#[test]
fn given_a_cached_answer_when_the_target_changes_then_the_next_identical_query_reads_the_new_data()
{
    block_on(async {
        let test_cases = [DevCacheChangeTestCase {
            description: "doubled order amounts after a rebuild",
            sql: "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1",
            change: "UPDATE main_marts.fct_orders SET net_amount = net_amount * 2",
            expected_answers_kept: 2,
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let_target_settle();
            let cache = tempfile::tempdir().expect("cache directory");
            let cache_dir: String = format!("--cache-dir={}", cache.path().display());
            let server = mcp_dev_server((&shop_root(), warehouse.path()), &[&cache_dir]);
            let first: String = mcp_query_csv(server.port, None, test_case.sql).await;
            let repeated: String = mcp_query_csv(server.port, None, test_case.sql).await;
            duckdb::Connection::open(warehouse.path().join("shop.duckdb"))
                .expect("the target opens for writing while dev runs")
                .execute_batch(test_case.change)
                .expect("change the target");
            let_target_settle();
            let after_change: String = mcp_query_csv(server.port, None, test_case.sql).await;
            let _ = dev_output(server);
            let uncached = mcp_dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
            let expected: String = mcp_query_csv(uncached.port, None, test_case.sql).await;
            assert_eq!(
                (
                    first.lines().count() > 1,
                    repeated == first,
                    after_change != first,
                    after_change == expected
                ),
                (true, true, true, true),
                "{}: the repeat answers the same, and after the change the answer is new and equals an uncached server's",
                test_case.description
            );
            assert_eq!(
                cached_answers(cache.path()),
                test_case.expected_answers_kept,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_contexts_sharing_a_cache_when_reading_an_rls_view_then_none_reads_anothers_rows() {
    block_on(async {
        let test_cases = [DevCacheContextTestCase {
            description: "DACH, then Nordics, then DACH again",
            sql: "SELECT orders.channel, orders.revenue FROM regional_sales GROUP BY 1",
            contexts: &["region=DACH", "region=Nordics", "region=DACH"],
            expected_first_equal: &[0, 1, 0],
            expected_answers_kept: 2,
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let_target_settle();
            let cache = tempfile::tempdir().expect("cache directory");
            let cache_dir: String = format!("--cache-dir={}", cache.path().display());
            let mut answers: Vec<String> = Vec::new();
            for context in test_case.contexts {
                let server = mcp_dev_server(
                    (&shop_root(), warehouse.path()),
                    &["--context", context, &cache_dir],
                );
                answers.push(mcp_query_csv(server.port, None, test_case.sql).await);
                let _ = dev_output(server);
            }
            let first_equal: Vec<usize> = answers
                .iter()
                .enumerate()
                .map(|(index, answer)| {
                    answers
                        .iter()
                        .position(|earlier| earlier == answer)
                        .unwrap_or(index)
                })
                .collect();
            assert_eq!(
                (first_equal, cached_answers(cache.path())),
                (
                    test_case.expected_first_equal.to_vec(),
                    test_case.expected_answers_kept
                ),
                "{}: {answers:?}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_concurrent_calls_when_querying_then_each_answers_as_alone() {
    block_on(async {
        let queries: &[&str] = &[
            "SELECT orders.channel, orders.revenue FROM sales GROUP BY 1",
            "SELECT metric_time__month, orders.revenue FROM sales GROUP BY 1",
            "SELECT orders.channel, orders.order_count FROM sales GROUP BY 1",
            "SELECT metric_time__month, orders.average_order_value FROM sales GROUP BY 1",
        ];
        let test_cases = [
            McpDevConcurrencyTestCase {
                description: "without a cache, each call opens the target at once",
                dev_arguments: &["--no-cache"],
                queries,
                expected_as_alone: true,
            },
            McpDevConcurrencyTestCase {
                description: "with a cache, the same queries at once read one answer each",
                dev_arguments: &[],
                queries,
                expected_as_alone: true,
            },
        ];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let alone_server = mcp_dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
            let mut expected: Vec<String> = Vec::new();
            for query in test_case.queries {
                expected.push(mcp_query_csv(alone_server.port, None, query).await);
            }
            let _ = dev_output(alone_server);
            let server = mcp_dev_server((&shop_root(), warehouse.path()), test_case.dev_arguments);
            let port: u16 = server.port;
            let answering: Vec<tokio::task::JoinHandle<String>> = test_case
                .queries
                .iter()
                .map(|query| tokio::spawn(async move { mcp_query_csv(port, None, query).await }))
                .collect();
            let mut together: Vec<String> = Vec::new();
            for answer in answering {
                together.push(answer.await.expect("the call finishes"));
            }
            assert_eq!(
                together == expected,
                test_case.expected_as_alone,
                "{}: {together:?}",
                test_case.description
            );
        }
    });
}
