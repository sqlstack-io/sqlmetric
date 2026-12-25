//! `sqlmetric dev`: the semantic views over the Postgres wire protocol, through a real Postgres driver.

use crate::helpers::{
    block_on, cached_answers, csv_differences, dev_client, dev_csv, dev_output, dev_server,
    differential_differences, edited, let_target_settle, mismatched, native_shop_warehouse,
    npgsql_csv, pgjdbc_csv, project, psql_csv, psycopg_csv, query_csv, replay_differences,
    shop_root, shop_warehouse, sqlmetric,
};
use crate::test_types::{
    DevCacheChangeTestCase, DevCacheContextTestCase, DevCatalogAnswerTestCase, DevColumnsTestCase,
    DevConcurrencyTestCase, DevDriverCatalogTestCase, DevDriverParityTestCase, DevFailureTestCase,
    DevListingTestCase, DevParityTestCase, DevQueryLogTestCase, DevRefusalTestCase,
    DevReplayTestCase, DevTypeChangeTestCase, ProjectSource, ShopEdit,
};

/// The message every refused statement gets.
const REFUSED: &str =
    "sqlmetric dev answers only queries over semantic views; this statement is refused";

/// The shared `datafusion.execution.batch_size` setting.
const BATCH_SIZE: &str = "SELECT value FROM information_schema.df_settings \
                          WHERE name = 'datafusion.execution.batch_size'";

/// `web_funnel`'s columns as pgjdbc names their types; `session_count` comes back from DuckDB as a HUGEINT, which no int8 holds, so it is numeric.
const WEB_FUNNEL_COLUMNS: &str = "\"COLUMN_NAME\",\"TYPE_NAME\"\n\
                                  \"metric_time__day\",\"timestamp\"\n\
                                  \"metric_time__week\",\"timestamp\"\n\
                                  \"metric_time__month\",\"timestamp\"\n\
                                  \"metric_time__quarter\",\"timestamp\"\n\
                                  \"metric_time__year\",\"timestamp\"\n\
                                  \"conversion_rate\",\"float8\"\n\
                                  \"sessions.session_count\",\"numeric\"\n\
                                  \"sessions.visitors\",\"int8\"\n";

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
            let cache: std::path::PathBuf = server.cache_home.path().join("sqlmetric");
            let (stdout, stderr) = dev_output(server);
            assert_eq!(
                stdout,
                format!(
                    "Starting on 127.0.0.1:{port} {}Caching answers in {}, each until the target's data changes\n",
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
            description: "a query log in a directory that does not exist",
            warehouse: native_shop_warehouse,
            arguments: &[
                "--port=1",
                "--log-queries=/nonexistent-sqlmetric-dir/queries.jsonl",
            ],
            expected_code: 5,
            expected_stdout: "",
            expected_stderr: &["error: cannot open the query log: "],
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

/// One row of a set-returning test query: `unnest(indkey)`, `generate_subscripts(indkey, 1)`, two `generate_series` and a cast one, NULL where its rows run out.
type SetReturningRow = (
    Option<i16>,
    Option<i32>,
    Option<i32>,
    Option<i32>,
    Option<i16>,
);

#[test]
fn given_a_drivers_catalog_statements_when_sent_to_dev_then_each_is_answered_as_postgres_would() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a set-returning function in a subquery inside CASE returns the subquery's rows, which PostgreSQL 17 answers",
                sql: "SELECT CASE WHEN true THEN (SELECT generate_series(1, 1)) END AS x",
                expected_csv: "\"x\"\n\"1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "version() reads as a PostgreSQL version, which SQLAlchemy parses",
                sql: "SELECT left(version(), 32) AS version",
                expected_csv: "\"version\"\n\"PostgreSQL 17.12 (sqlmetric dev \"\n",
            },
            DevCatalogAnswerTestCase {
                description: "to_regtype gives a type, by name or qualified, written as format_type names it, and NULL for a type the server lacks",
                sql: "SELECT to_regtype('int4') AS int4, to_regtype('PG_Catalog.TEXT') AS text, \
                      to_regtype('hstore') AS hstore",
                expected_csv: "\"int4\",\"text\",\"hstore\"\n\"integer\",\"text\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "json_build_object writes each key with its value, NULL as null",
                sql: "SELECT json_build_object('name', 'int4', 'length', 4, 'default', NULL) AS object",
                expected_csv: "\"object\"\n\"{\"\"name\"\" : \"\"int4\"\", \"\"length\"\" : 4, \"\"default\"\" : null}\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "SHOW answers the settings drivers read as PostgreSQL 17.12 does",
                sql: "SHOW server_version; SHOW server_version_num; SHOW standard_conforming_strings; \
                      SHOW client_encoding; SHOW transaction isolation level",
                expected_csv: "\"server_version\"\n\"17.12\"\n\"170012\"\n\"on\"\n\"UTF8\"\n\"read committed\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "current_setting answers as SHOW does, by any case of the name, and NULL for an unknown one when missing_ok",
                sql: "SELECT current_setting('server_version_num') AS num, current_setting('BLOCK_SIZE') AS block, \
                      current_setting('nope', true) AS missing, \
                      current_setting('server_version_num', CAST(NULL AS BOOLEAN)) AS strict",
                expected_csv: "\"num\",\"block\",\"missing\",\"strict\"\n\"170012\",\"8192\",,\n",
            },
            DevCatalogAnswerTestCase {
                description: "a constraint's key array counts from 1, matches ANY and unnests, as PostgreSQL 17 does",
                sql: "SELECT conkey[0] AS before_start, conkey[1] AS first, conkey[3] AS third, array_lower(conkey, 1) AS lower, \
                      (SELECT count(*) FROM pg_catalog.pg_constraint WHERE 20 = ANY(conkey)) AS with_20, \
                      (SELECT max(attnum) FROM (SELECT unnest(conkey) AS attnum FROM pg_catalog.pg_constraint \
                      WHERE conname = 'pg_proc_proname_args_nsp_index') u) AS last_key \
                      FROM pg_catalog.pg_constraint WHERE conname = 'pg_proc_proname_args_nsp_index'",
                expected_csv: "\"before_start\",\"first\",\"third\",\"lower\",\"with_20\",\"last_key\"\n,\"2\",\"3\",\"1\",\"1\",\"20\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "the catalog tables whose arrays are typed are still listed as tables, as PostgreSQL 17 lists them",
                sql: "SELECT relname, relkind FROM pg_catalog.pg_class WHERE relname IN ('pg_constraint', 'pg_index') ORDER BY relname",
                expected_csv: "\"relname\",\"relkind\"\n\"pg_constraint\",\"r\"\n\"pg_index\",\"r\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "information_schema lists no key or constraint of a semantic view, under PostgreSQL's columns, since a semantic view has none",
                sql: "SELECT constraint_name, table_name, column_name, ordinal_position, position_in_unique_constraint \
                      FROM information_schema.key_column_usage WHERE table_schema = 'public' \
                      UNION ALL SELECT constraint_name, table_name, constraint_type, NULL, NULL \
                      FROM information_schema.table_constraints WHERE table_schema = 'public' AND nulls_distinct IS NULL AND enforced IS NULL \
                      UNION ALL SELECT constraint_name, unique_constraint_name, delete_rule, NULL, NULL \
                      FROM information_schema.referential_constraints WHERE constraint_schema = 'public' AND match_option IS NULL \
                      UNION ALL SELECT constraint_name, table_name, column_name, NULL, NULL \
                      FROM information_schema.constraint_column_usage WHERE table_schema = 'public'",
                expected_csv: "\"constraint_name\",\"table_name\",\"column_name\",\"ordinal_position\",\"position_in_unique_constraint\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "information_schema lists pg_catalog's own keys as PostgreSQL 17 does, on the fallback too",
                sql: "SELECT constraint_name, column_name, ordinal_position FROM information_schema.key_column_usage \
                      WHERE table_name = 'pg_namespace' AND 'a' ~ 'a' ORDER BY 1, 3",
                expected_csv: "\"constraint_name\",\"column_name\",\"ordinal_position\"\n\"pg_namespace_nspname_index\",\"nspname\",\"1\"\n\"pg_namespace_oid_index\",\"oid\",\"1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "information_schema.schemata names the database clients connect to, on the fallback too",
                sql: "SELECT catalog_name, schema_name FROM information_schema.schemata WHERE 'a' ~ 'a' ORDER BY 2",
                expected_csv: "\"catalog_name\",\"schema_name\"\n\"sqlmetric\",\"information_schema\"\n\"sqlmetric\",\"pg_catalog\"\n\"sqlmetric\",\"pg_toast\"\n\"sqlmetric\",\"public\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "dev's catalog holds no row policy, publication or foreign key, which psql's \\d and pgcli are answered no rows by: should it ever hold one, empty_catalogs answers them wrongly and must change",
                sql: "SELECT (SELECT count(*) FROM pg_catalog.pg_policy) AS policies, \
                      (SELECT count(*) FROM pg_catalog.pg_publication) AS publications, \
                      (SELECT count(*) FROM pg_catalog.pg_publication_namespace) AS namespaces, \
                      (SELECT count(*) FROM pg_catalog.pg_publication_rel) AS relations, \
                      (SELECT count(*) FROM pg_catalog.pg_constraint WHERE contype = 'f') AS foreign_keys",
                expected_csv: "\"policies\",\"publications\",\"namespaces\",\"relations\",\"foreign_keys\"\n\"0\",\"0\",\"0\",\"0\",\"0\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "functions in FROM answer one column named by their alias, as Grafana's search path read needs: a scalar as one row, a series of computed bounds, and the search path and user",
                sql: "SELECT s, i, user = current_user AS same FROM string_to_array(current_setting('search_path'), ',') s, \
                      generate_series(1, 1 + 1) AS i ORDER BY i",
                expected_csv: "\"s\",\"i\",\"same\"\n\"{public}\",\"1\",\"t\"\n\"{public}\",\"2\",\"t\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "ARRAY(SELECT ...) answers the subquery's rows in its order, correlated or not, and an empty array for none",
                sql: "SELECT array_to_string(array(SELECT a.attname FROM pg_catalog.pg_attribute a \
                      WHERE a.attrelid = c.oid AND a.attnum > 0 ORDER BY a.attnum DESC), ',') AS columns, \
                      array(SELECT 1 WHERE false) AS none FROM pg_catalog.pg_class c WHERE c.relname = 'pg_am'",
                expected_csv: "\"columns\",\"none\"\n\"amtype,amhandler,amname,oid\",\"{}\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "SHOW answers the time zone under PostgreSQL's name for it",
                sql: "SHOW timezone",
                expected_csv: "\"TimeZone\"\n\"Etc/UTC\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "psql's sizes, visibility and descriptions: a view stores nothing and has no comment, PostgreSQL's own objects keep theirs",
                sql: "SELECT pg_size_pretty(pg_table_size(c.oid)) AS size, pg_size_pretty(CAST(10239 AS bigint)) AS below, \
                      pg_size_pretty(CAST(10240 AS bigint)) AS kb, pg_size_pretty(CAST(20971519 AS bigint)) AS mb, \
                      pg_type_is_visible(23) AS visible, obj_description(c.oid, 'pg_class') AS view_comment, \
                      obj_description(23, 'pg_type') AS int4_comment \
                      FROM pg_catalog.pg_class c WHERE c.relname = 'sales'",
                expected_csv: "\"size\",\"below\",\"kb\",\"mb\",\"visible\",\"view_comment\",\"int4_comment\"\n\
                               \"0 bytes\",\"10239 bytes\",\"10 kB\",\"20 MB\",\"t\",,\"-2 billion to 2 billion integer, 4-byte storage\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "savepoints around psycopg's type lookup are acknowledged",
                sql: "BEGIN; SAVEPOINT lookup; ROLLBACK TO SAVEPOINT lookup; RELEASE SAVEPOINT lookup; COMMIT",
                expected_csv: "",
            },
            DevCatalogAnswerTestCase {
                description: "a correlated subquery that is not aggregated reads the one row it matches",
                sql: "SELECT t.typname, CASE WHEN true THEN (SELECT u.typlen FROM pg_catalog.pg_type u \
                      WHERE u.typname = t.typname) END AS typlen \
                      FROM pg_catalog.pg_type t WHERE t.typname IN ('int4', 'text') ORDER BY 1",
                expected_csv: "\"typname\",\"typlen\"\n\"int4\",\"4\"\n\"text\",\"-1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a condition on the outer row alone, as SQLAlchemy's column defaults read, holds or leaves NULL",
                sql: "SELECT t.typname, CASE WHEN t.typbyval THEN (SELECT u.typlen FROM pg_catalog.pg_type u \
                      WHERE t.typbyval AND u.typname = t.typname) END AS typlen \
                      FROM pg_catalog.pg_type t WHERE t.typname IN ('int4', 'text') ORDER BY 1",
                expected_csv: "\"typname\",\"typlen\"\n\"int4\",\"4\"\n\"text\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "an outer column in the subquery's result, as SQLAlchemy's identity columns read, combines with the row matched",
                sql: "SELECT t.typname, CASE WHEN true THEN (SELECT json_build_object('name', t.typname, 'length', u.typlen) \
                      FROM pg_catalog.pg_type u WHERE u.typname = t.typname) END AS matched, \
                      CASE WHEN true THEN (SELECT json_build_object('name', t.typname, 'length', u.typlen) \
                      FROM pg_catalog.pg_type u WHERE u.typname = t.typname || '_missing') END AS unmatched \
                      FROM pg_catalog.pg_type t WHERE t.typname IN ('int4', 'text') ORDER BY 1",
                expected_csv: "\"typname\",\"matched\",\"unmatched\"\n\
                               \"int4\",\"{\"\"name\"\" : \"\"int4\"\", \"\"length\"\" : 4}\",\n\
                               \"text\",\"{\"\"name\"\" : \"\"text\"\", \"\"length\"\" : -1}\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "an outer column added to an aggregate over no groups keeps the aggregate's one row, matched or not, unnamed too",
                sql: "SELECT * FROM (SELECT t.typname, CASE WHEN true THEN (SELECT count(*) + t.typlen \
                      FROM pg_catalog.pg_type u WHERE u.typname = t.typname) END AS matched, \
                      CASE WHEN true THEN (SELECT count(*) + t.typlen FROM pg_catalog.pg_type u \
                      WHERE u.typname = t.typname || '_missing') END \
                      FROM pg_catalog.pg_type t WHERE t.typname IN ('int4', 'text')) AS q (typname, matched, unmatched) \
                      ORDER BY 1",
                expected_csv: "\"typname\",\"matched\",\"unmatched\"\n\"int4\",\"5\",\"4\"\n\"text\",\"0\",\"-1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "pg_index's vectors count from zero in subscripts, slices, bounds, positions and text, as Tableau reads them",
                sql: "SELECT indkey[0] AS first, indkey[1] AS second, indkey[2] AS past_end, indclass[0] AS opclass, \
                      indkey[0:1] AS slice, array_lower(indkey, 1) AS lower, array_upper(indkey, 1) AS upper, \
                      array_position(indkey, 2::int2) AS position, indkey::text AS text \
                      FROM pg_catalog.pg_index WHERE indexrelid = 2837",
                expected_csv: "\"first\",\"second\",\"past_end\",\"opclass\",\"slice\",\"lower\",\"upper\",\"position\",\"text\"\n\
                               \"1\",\"2\",,\"1981\",\"{1,2}\",\"0\",\"1\",\"1\",\"1 2\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a vector read through an alias or a CASE counts from zero too",
                sql: "SELECT i.indkey[0] AS renamed, (CASE WHEN i.indisunique THEN i.indkey END)[1] AS chosen \
                      FROM pg_catalog.pg_index AS i WHERE i.indexrelid = 2837",
                expected_csv: "\"renamed\",\"chosen\"\n\"1\",\"2\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "booleans and vectors compare with PostgreSQL's text for them, and name reads as text",
                sql: "SELECT (SELECT count(*) FROM pg_catalog.pg_index WHERE indisprimary = 'tr') AS primary_keys, \
                      (SELECT count(*) FROM pg_catalog.pg_index WHERE indkey = '01  2') AS first_two, \
                      (SELECT count(*) FROM pg_catalog.pg_index WHERE 2 = ANY(indkey)) AS any_second, \
                      'test'::name AS name",
                expected_csv: "\"primary_keys\",\"first_two\",\"any_second\",\"name\"\n\"102\",\"45\",\"103\",\"test\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "set-returning functions in a SELECT list return rows, paired up and padded with NULL as PostgreSQL pairs them",
                sql: "SELECT generate_series(1, 2) AS a, generate_series(1, 3) AS b, \
                      generate_subscripts(ARRAY[5, 6, 7], 1, true) AS c",
                expected_csv: "\"a\",\"b\",\"c\"\n\"1\",\"1\",\"3\"\n\"2\",\"2\",\"2\"\n,\"3\",\"1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a vector's subscripts, as Superset reads index columns, count from zero and pair up with its unnested elements",
                sql: "SELECT unnest(indkey) AS attnum, generate_subscripts(indkey, 1) AS ord \
                      FROM pg_catalog.pg_index WHERE indexrelid = 2837 ORDER BY 2",
                expected_csv: "\"attnum\",\"ord\"\n\"1\",\"0\"\n\"2\",\"1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "psql's \\d reads each column's default and collation with correlated subqueries, the collation's comparing the outer row by <>, and answers as PostgreSQL 17 does",
                sql: "SELECT a.attname, \
                      (SELECT pg_catalog.pg_get_expr(d.adbin, d.adrelid, true) FROM pg_catalog.pg_attrdef d \
                       WHERE d.adrelid = a.attrelid AND d.adnum = a.attnum AND a.atthasdef) AS def, \
                      (SELECT c.collname FROM pg_catalog.pg_collation c, pg_catalog.pg_type t \
                       WHERE c.oid = a.attcollation AND t.oid = a.atttypid AND a.attcollation <> t.typcollation) AS attcollation \
                      FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class r ON a.attrelid = r.oid \
                      WHERE r.relname = 'sales' AND a.attnum > 0 ORDER BY a.attnum LIMIT 1",
                expected_csv: "\"attname\",\"def\",\"attcollation\"\n\"metric_time__day\",,\n",
            },
        ];
        for test_case in test_cases {
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
        let prepared: Vec<tokio_postgres::Row> = client
            .query(
                "SELECT indkey[0] AS first, indkey[1] AS second, array_lower(indkey, 1) AS lower \
                 FROM pg_catalog.pg_index WHERE indexrelid = 2837",
                &[],
            )
            .await
            .expect("a prepared read of a vector is answered");
        assert_eq!(
            (
                prepared[0].get::<_, i16>("first"),
                prepared[0].get::<_, i16>("second"),
                prepared[0].get::<_, i32>("lower"),
            ),
            (1, 2, 0),
            "a prepared statement, planned twice, still counts a vector from zero"
        );
        let namespaces: Vec<Option<String>> = client
            .query(
                "SELECT (SELECT n.nspname FROM pg_catalog.pg_namespace n \
                 WHERE n.oid = t.typnamespace AND t.typname = $1) AS nsp \
                 FROM pg_catalog.pg_type t WHERE t.typname IN ('int4', 'text') ORDER BY t.typname",
                &[&"int4"],
            )
            .await
            .expect("a prepared correlated subquery with a parameter is answered")
            .iter()
            .map(|row: &tokio_postgres::Row| row.get(0))
            .collect();
        assert_eq!(
            namespaces,
            [Some("pg_catalog".to_owned()), None],
            "a prepared correlated subquery reading a parameter answers as PostgreSQL 17 does, not NULL"
        );
        let named: Option<String> = client
            .query_one(
                "SELECT (SELECT n.nspname FROM pg_catalog.pg_namespace n WHERE n.nspname = $1) AS nsp",
                &[&"pg_catalog"],
            )
            .await
            .expect("a prepared subquery reading only a parameter is answered")
            .get(0);
        assert_eq!(
            named.as_deref(),
            Some("pg_catalog"),
            "a prepared subquery reading only a parameter answers as PostgreSQL 17 does, not NULL"
        );
        let set_returning: tokio_postgres::Statement = client
            .prepare(
                "SELECT unnest(indkey) AS attnum, generate_subscripts(indkey, 1) AS ord, \
                 generate_series(1, 2) AS g, generate_series(array_lower(indkey, 1), array_upper(indkey, 1)) AS bounds, \
                 generate_series(1, 3)::int2 AS small FROM pg_catalog.pg_index WHERE indexrelid = 2837",
            )
            .await
            .expect("a prepared set-returning function is described");
        assert_eq!(
            set_returning
                .columns()
                .iter()
                .map(|column: &tokio_postgres::Column| column.type_().name())
                .collect::<Vec<&str>>(),
            ["int2", "int4", "int4", "int4", "int2"],
            "a prepared statement describes a set-returning function's column as the type of its rows, as PostgreSQL 17 does"
        );
        let rows: Vec<SetReturningRow> = client
            .query(&set_returning, &[])
            .await
            .expect("a prepared set-returning function is answered")
            .iter()
            .map(|row: &tokio_postgres::Row| {
                (row.get(0), row.get(1), row.get(2), row.get(3), row.get(4))
            })
            .collect();
        assert_eq!(
            rows,
            [
                (Some(1), Some(0), Some(1), Some(0), Some(1)),
                (Some(2), Some(1), Some(2), Some(1), Some(2)),
                (None, None, None, None, Some(3)),
            ],
            "a prepared statement, analyzed twice, returns a set-returning function's rows once, paired up as PostgreSQL 17 pairs them"
        );
        let grouped: tokio_postgres::Error = client
            .simple_query("SELECT generate_series(1, 2) AS g GROUP BY 1")
            .await
            .expect_err("a set-returning function's rows grouped in its own SELECT are refused");
        assert!(
            grouped.as_db_error().is_some_and(|error| {
                error.message().ends_with(
                "sqlmetric dev cannot group or aggregate a set-returning function's rows, such as \
                 generate_series's, in the same SELECT"
            )
            }),
            "grouping a set-returning function's rows is refused, not answered as one list: {grouped}"
        );
        let compared: tokio_postgres::Row = client
            .query_one(
                "SELECT count(*) AS first_two FROM pg_catalog.pg_index WHERE indkey = $1",
                &[&"1 2"],
            )
            .await
            .expect("a vector compared with a text parameter is answered");
        assert_eq!(
            compared.get::<_, i64>("first_two"),
            45,
            "a vector compares with a text parameter by its text, as PostgreSQL compares them"
        );
        client
            .simple_query("BEGIN")
            .await
            .expect("BEGIN is answered");
        assert!(
            client
                .simple_query("SELECT no_such_function()")
                .await
                .is_err()
        );
        let error: tokio_postgres::Error = client
            .simple_query("ROLLBACK TO SAVEPOINT lookup")
            .await
            .expect_err("a failed transaction has no savepoint to return to");
        assert_eq!(
            error.as_db_error().map(|error| error.message()),
            Some(
                "sqlmetric dev keeps no savepoints, so a failed transaction cannot return to one; roll back the whole transaction"
            ),
        );
        client
            .simple_query("ROLLBACK")
            .await
            .expect("ROLLBACK is answered");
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
                description: "a subquery passed to a function other than as ARRAY answers it, which DataFusion would drop",
                statement: "SELECT array_to_string(array(SELECT 'toast.' || x FROM unnest(make_array('a')) x LIMIT 1), ', ')",
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot pass a subquery to a function, as array(SELECT ...) does; this statement is refused",
            },
            DevRefusalTestCase {
                description: "Sigma's series in FROM reads the outer row, which DataFusion cannot plan, in a query DataFusion answers, here for its regular expression",
                statement: "SELECT array(SELECT i FROM generate_series(array_lower(c.conkey, 1), array_upper(c.conkey, 1)) i) FROM pg_constraint c WHERE c.conname ~ 'pg_index'",
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot answer a set-returning function in FROM that reads another table's row, as generate_series(...) does; this statement is refused",
            },
            DevRefusalTestCase {
                description: "a LATERAL subquery's subscripts read the preceding row",
                statement: "SELECT s.k FROM pg_index i, LATERAL (SELECT generate_subscripts(i.indkey, 1) AS k) s",
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot answer a set-returning function in FROM that reads another table's row, as LATERAL (SELECT generate_subscripts(...)) does; this statement is refused",
            },
            DevRefusalTestCase {
                description: "a time-shifted metric without metric time is refused with the diagnostic compile gives, not the optimizer rule that met it",
                statement: "SELECT MAX(\"orders.revenue_yoy_growth\") FROM sales",
                expected_code: "0A000",
                expected_message: "error[SM012]: metric \"orders.revenue\": a time shift needs the query to group by metric_time",
            },
            DevRefusalTestCase {
                description: "a series dev would hold in memory past its limit stops with a named error before the server runs out of memory",
                statement: "SELECT count(*) FROM (SELECT generate_series(1, 300000000) AS g) s",
                expected_code: "54000",
                expected_message: "sqlmetric dev answers a generate_series of at most 10000000 values; this one has 300000000",
            },
            DevRefusalTestCase {
                description: "a series in FROM of literal bounds, which a client could not cancel, stops at the same limit",
                statement: "SELECT count(*) FROM generate_series(1, 300000000) g",
                expected_code: "54000",
                expected_message: "sqlmetric dev answers a generate_series of at most 10000000 values; this one has 300000000",
            },
            DevRefusalTestCase {
                description: "a set-returning function in a CASE result, which PostgreSQL 17 refuses rather than answer its rows",
                statement: "SELECT CASE WHEN true THEN generate_series(1, 2) END",
                expected_code: "0A000",
                expected_message: "set-returning functions are not allowed in CASE",
            },
            DevRefusalTestCase {
                description: "a set-returning function in a CASE condition, which must not return a set",
                statement: "SELECT CASE WHEN generate_series(1, 2) > 1 THEN 1 END",
                expected_code: "42804",
                expected_message: "argument of CASE/WHEN must not return a set",
            },
            DevRefusalTestCase {
                description: "a set-returning function in COALESCE, refused as in CASE",
                statement: "SELECT coalesce(generate_series(1, 2), 0)",
                expected_code: "0A000",
                expected_message: "set-returning functions are not allowed in COALESCE",
            },
            DevRefusalTestCase {
                description: "DBeaver's sizes compare an oid with a schema's name, which PostgreSQL 17 reads as no oid",
                statement: "SELECT c.oid, pg_catalog.pg_total_relation_size(c.oid) AS total_rel_size FROM pg_class c WHERE c.relnamespace='public'",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type oid: \"public\"",
            },
            DevRefusalTestCase {
                description: "a smallint compared with text that is no number, on the right as on the left",
                statement: "SELECT a.attnum FROM pg_attribute a WHERE 'x' = a.attnum",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type smallint: \"x\"",
            },
            DevRefusalTestCase {
                description: "a view has no rows to read",
                statement: "SELECT * FROM sales",
                expected_code: "XX000",
                expected_message: "Error during planning: semantic view \"sales\" answers only SUM, MIN or MAX of its metrics, grouped by its dimensions; it has no rows to read",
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
                description: "a subquery passed to a function is refused at parse time too",
                statement: "SELECT array_to_string(array(SELECT 'toast.' || x FROM unnest(make_array('a')) x LIMIT 1), ', ')",
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot pass a subquery to a function, as array(SELECT ...) does; this statement is refused",
            },
            DevRefusalTestCase {
                description: "SELECT INTO is refused over the extended protocol too",
                statement: "SELECT 1 AS x INTO copied",
                expected_code: "0A000",
                expected_message: REFUSED,
            },
            DevRefusalTestCase {
                description: "a function outside the allowlist over a view is refused at parse time",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE version() LIKE '%DataFusion%'",
                expected_code: "0A000",
                expected_message: "a query over a semantic view may call only the listed scalar functions; version() is not allowed",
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

#[test]
fn given_an_aggregate_over_a_view_when_asked_over_dev_then_rows_match_sqlmetric_query() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let target: String = format!(
            "--target={}",
            warehouse.path().join("shop.duckdb").display()
        );
        let test_cases = [
            DevParityTestCase {
                description: "additive and ratio metrics by month, through the view's default filter",
                dev_arguments: &[],
                sql: "SELECT metric_time__month, SUM(\"orders.revenue\") AS \"orders.revenue\", \
                      SUM(\"orders.order_count\") AS \"orders.order_count\", \
                      MAX(\"orders.average_order_value\") AS \"orders.average_order_value\" \
                      FROM sales GROUP BY metric_time__month",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue,orders.order_count,orders.average_order_value",
                    "--group-by",
                    "metric_time__month",
                ],
            },
            DevParityTestCase {
                description: "a share of the total by two dimensions, filtered on one of them",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\", \"customer__plan_tier\", \
                      MIN(channel_share) AS channel_share, SUM(\"orders.revenue\") AS \"orders.revenue\" \
                      FROM sales WHERE \"orders.status\" <> 'cancelled' AND \"orders.channel\" IN ('web', 'store') \
                      GROUP BY 1, 2",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "channel_share,orders.revenue",
                    "--group-by",
                    "orders.channel,customer__plan_tier",
                    "--where",
                    "orders.status <> 'cancelled' AND orders.channel IN ('web', 'store')",
                ],
            },
            DevParityTestCase {
                description: "a BI tool's subquery, alias and outer cast over another view, with a time range",
                dev_arguments: &[],
                sql: "SELECT t.month AS metric_time__month, CAST(t.net AS DOUBLE) AS net_revenue, t.rate AS refund_rate \
                      FROM (SELECT f.metric_time__month AS month, SUM(f.net_revenue) AS net, MAX(f.refund_rate) AS rate \
                            FROM finance AS f \
                            WHERE f.metric_time__month BETWEEN TIMESTAMP '2024-06-01' AND TIMESTAMP '2025-03-01' \
                            GROUP BY f.metric_time__month) AS t",
                expected_as_query: &[
                    "--view",
                    "finance",
                    "--metrics",
                    "net_revenue,refund_rate",
                    "--group-by",
                    "metric_time__month",
                    "--where",
                    "metric_time__month BETWEEN TIMESTAMP '2024-06-01' AND TIMESTAMP '2025-03-01'",
                ],
            },
            DevParityTestCase {
                description: "a view's rls applies with the server's context",
                dev_arguments: &["--context", "region=DACH"],
                sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                      FROM regional_sales GROUP BY 1",
                expected_as_query: &[
                    "--view",
                    "regional_sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                    "--context",
                    "region=DACH",
                ],
            },
            DevParityTestCase {
                description: "a client OR stays inside its own condition and cannot widen rls",
                dev_arguments: &["--context", "region=DACH"],
                sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                      FROM regional_sales WHERE \"orders.channel\" LIKE 'w%' OR \"orders.channel\" IS NOT NULL GROUP BY 1",
                expected_as_query: &[
                    "--view",
                    "regional_sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                    "--context",
                    "region=DACH",
                ],
            },
            DevParityTestCase {
                description: "LIKE on a dimension, with the escape DataFusion assumes",
                dev_arguments: &[],
                sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                      FROM sales WHERE \"orders.channel\" LIKE 'w%' GROUP BY 1",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "orders.channel",
                    "--where",
                    "orders.channel LIKE 'w%'",
                ],
            },
            DevParityTestCase {
                description: "Metabase's month bucket of a day column reads metric time by month",
                dev_arguments: &[],
                sql: "SELECT date_trunc('month', \"public\".\"sales\".\"metric_time__day\") AS metric_time__month, \
                      SUM(\"public\".\"sales\".\"orders.revenue\") AS \"orders.revenue\" FROM \"public\".\"sales\" \
                      GROUP BY date_trunc('month', \"public\".\"sales\".\"metric_time__day\")",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "metric_time__month",
                ],
            },
            DevParityTestCase {
                description: "Tableau's quarter of a cast month, by a text cast of a dimension, with a distinct count",
                dev_arguments: &[],
                sql: "SELECT DATE_TRUNC('QUARTER', CAST(\"sales\".\"metric_time__month\" AS TIMESTAMP)) AS metric_time__quarter, \
                      CAST(\"sales\".\"orders.channel\" AS TEXT) AS \"orders.channel\", \
                      MAX(\"sales\".\"orders.order_count\") AS \"orders.order_count\" \
                      FROM \"public\".\"sales\" \"sales\" GROUP BY 1, 2",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.order_count",
                    "--group-by",
                    "metric_time__quarter,orders.channel",
                ],
            },
            DevParityTestCase {
                description: "a date cast of a month bucket and the year of a day read metric time at those grains",
                dev_arguments: &[],
                sql: "SELECT make_date(t.y, 1, 1) AS metric_time__year, t.r AS \"orders.revenue\" \
                      FROM (SELECT CAST(EXTRACT(YEAR FROM metric_time__day) AS INTEGER) AS y, SUM(\"orders.revenue\") AS r \
                            FROM sales GROUP BY 1) AS t",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "metric_time__year",
                ],
            },
            DevParityTestCase {
                description: "two group-bys that read the same bucket keep a field each",
                dev_arguments: &[],
                sql: "SELECT t.a AS metric_time__month, t.r AS \"orders.revenue\" \
                      FROM (SELECT date_trunc('month', metric_time__day) AS a, date_trunc('month', metric_time__month) AS b, \
                                   SUM(\"orders.revenue\") AS r \
                            FROM sales GROUP BY 1, 2) AS t",
                expected_as_query: &[
                    "--view",
                    "sales",
                    "--metrics",
                    "orders.revenue",
                    "--group-by",
                    "metric_time__month",
                ],
            },
            DevParityTestCase {
                description: "metrics with no group-by answer one row",
                dev_arguments: &[],
                sql: "SELECT SUM(\"sessions.session_count\") AS \"sessions.session_count\", \
                      MAX(conversion_rate) AS conversion_rate FROM web_funnel",
                expected_as_query: &[
                    "--view",
                    "web_funnel",
                    "--metrics",
                    "sessions.session_count,conversion_rate",
                ],
            },
        ];
        for test_case in test_cases {
            let server = dev_server((&shop_root(), warehouse.path()), test_case.dev_arguments);
            let client = dev_client(&server).await;
            let served: String = dev_csv(&client, test_case.sql).await;
            assert_eq!(
                csv_differences(&served, &query_csv(&target, test_case.expected_as_query)),
                Vec::<String>::new(),
                "{}:\n{served}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_metric_read_other_than_through_sum_min_or_max_when_asked_over_dev_then_it_is_refused() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "an average of a ratio would re-aggregate it",
                statement: "SELECT AVG(\"orders.average_order_value\") FROM sales",
                expected_code: "XX000",
                expected_message: "Error during planning: metric \"orders.average_order_value\" of semantic view \"sales\" can be read only through SUM, MIN or MAX, grouped by the view's dimensions",
            },
            DevRefusalTestCase {
                description: "a count of a metric counts rows the view does not have",
                statement: "SELECT \"orders.channel\", COUNT(\"orders.revenue\") FROM sales GROUP BY 1",
                expected_code: "XX000",
                expected_message: "Error during planning: metric \"orders.revenue\" of semantic view \"sales\" can be read only through SUM, MIN or MAX, grouped by the view's dimensions",
            },
            DevRefusalTestCase {
                description: "a metric grouped by is not a dimension",
                statement: "SELECT \"orders.revenue\", SUM(\"orders.order_count\") FROM sales GROUP BY 1",
                expected_code: "XX000",
                expected_message: "Error during planning: metric \"orders.revenue\" of semantic view \"sales\" can be read only through SUM, MIN or MAX, grouped by the view's dimensions",
            },
            DevRefusalTestCase {
                description: "a metric in WHERE would filter rows the view does not have",
                statement: "SELECT SUM(\"orders.order_count\") FROM sales WHERE \"orders.revenue\" > 10",
                expected_code: "XX000",
                expected_message: "Error during planning: metric \"orders.revenue\" of semantic view \"sales\" can be read only through SUM, MIN or MAX in the select list, not in WHERE",
            },
            DevRefusalTestCase {
                description: "weeks truncated to months would merge a week that spans two months",
                statement: "SELECT date_trunc('month', metric_time__week), SUM(\"orders.revenue\") FROM sales GROUP BY 1",
                expected_code: "XX000",
                expected_message: "Error during planning: a query on semantic view \"sales\" groups by its dimensions, or by date_trunc, EXTRACT(YEAR) or a cast of one; date_trunc(Utf8(\"month\"), sales.metric_time__week) is not one",
            },
            DevRefusalTestCase {
                description: "the month of the year merges the same month of every year",
                statement: "SELECT EXTRACT(MONTH FROM metric_time__day), SUM(\"orders.revenue\") FROM sales GROUP BY 1",
                expected_code: "XX000",
                expected_message: "Error during planning: a query on semantic view \"sales\" groups by its dimensions, or by date_trunc, EXTRACT(YEAR) or a cast of one; date_part(Utf8(\"month\"), sales.metric_time__day) is not one",
            },
            DevRefusalTestCase {
                description: "a cast of text to a number may merge values",
                statement: "SELECT CAST(\"orders.channel\" AS INT), SUM(\"orders.revenue\") FROM sales GROUP BY 1",
                expected_code: "XX000",
                expected_message: "Error during planning: a query on semantic view \"sales\" groups by its dimensions, or by date_trunc, EXTRACT(YEAR) or a cast of one; CAST(sales.orders.channel AS Int32) is not one",
            },
            DevRefusalTestCase {
                description: "an aggregate over an ungrouped dimension",
                statement: "SELECT MAX(\"orders.channel\") FROM sales",
                expected_code: "XX000",
                expected_message: "Error during planning: a query on semantic view \"sales\" selects SUM, MIN or MAX of its metrics; max(sales.orders.channel) reads none",
            },
            DevRefusalTestCase {
                description: "division in WHERE truncates integers in DataFusion but not in DuckDB",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE CAST(\"orders.status\" AS INT) / 2 = 1",
                expected_code: "XX000",
                expected_message: "Error during planning: the operator / is not supported in WHERE",
            },
            DevRefusalTestCase {
                description: "a function call in WHERE is not in the filter grammar",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE upper(\"orders.channel\") = 'WEB'",
                expected_code: "XX000",
                expected_message: "Error during planning: a WHERE condition on a semantic view takes columns, literals, comparisons and casts; ScalarFunction is not supported",
            },
            DevRefusalTestCase {
                description: "the server's version in WHERE would be folded into a literal the filter accepts",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE version() LIKE '%DataFusion%'",
                expected_code: "0A000",
                expected_message: "a query over a semantic view may call only the listed scalar functions; version() is not allowed",
            },
            DevRefusalTestCase {
                description: "the session's database in WHERE",
                statement: "SELECT SUM(\"orders.revenue\") FROM sales WHERE current_database() = 'sqlmetric'",
                expected_code: "0A000",
                expected_message: "a query over a semantic view may call only the listed scalar functions; current_database() is not allowed",
            },
            DevRefusalTestCase {
                description: "a session function the engine does not compute beside a view's aggregate in the select list",
                statement: "SELECT inet_server_addr(), SUM(\"orders.revenue\") FROM sales",
                expected_code: "0A000",
                expected_message: "a query over a semantic view may call only the listed scalar functions; inet_server_addr() is not allowed",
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
        for (description, statement) in [
            (
                "a catalog query reading no view keeps every function, so clients can introspect",
                "SELECT version()",
            ),
            (
                "allowed functions above a view's aggregate",
                "SELECT round(SUM(\"orders.revenue\"), 2), ln(SUM(\"orders.revenue\")::float8) FROM sales",
            ),
        ] {
            let answered = client.simple_query(statement).await;
            assert!(answered.is_ok(), "{description}: {answered:?}");
        }
    });
}

#[test]
fn given_a_cached_answer_when_the_target_changes_then_the_next_identical_query_reads_the_new_data()
{
    block_on(async {
        let test_cases = [DevCacheChangeTestCase {
            description: "doubled order amounts after a rebuild",
            sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                  FROM sales GROUP BY 1 ORDER BY 1",
            change: "UPDATE main_marts.fct_orders SET net_amount = net_amount * 2",
            expected_answers_kept: 2,
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let_target_settle();
            let cache = tempfile::tempdir().expect("cache directory");
            let cache_dir: String = format!("--cache-dir={}", cache.path().display());
            let server = dev_server((&shop_root(), warehouse.path()), &[&cache_dir]);
            let client = dev_client(&server).await;
            let first: String = dev_csv(&client, test_case.sql).await;
            let repeated: String = dev_csv(&client, test_case.sql).await;
            duckdb::Connection::open(warehouse.path().join("shop.duckdb"))
                .expect("the target opens for writing while dev runs")
                .execute_batch(test_case.change)
                .expect("change the target");
            let_target_settle();
            let after_change: String = dev_csv(&client, test_case.sql).await;
            drop(client);
            let _ = dev_output(server);
            let uncached = dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
            let expected: String = dev_csv(&dev_client(&uncached).await, test_case.sql).await;
            assert_eq!(
                (
                    repeated == first,
                    after_change != first,
                    after_change == expected
                ),
                (true, true, true),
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
            sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                  FROM regional_sales GROUP BY 1 ORDER BY 1",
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
                let server = dev_server(
                    (&shop_root(), warehouse.path()),
                    &["--context", context, &cache_dir],
                );
                answers.push(dev_csv(&dev_client(&server).await, test_case.sql).await);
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
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_concurrent_clients_when_querying_then_each_answers_as_alone() {
    block_on(async {
        let queries: &[&str] = &[
            "SELECT \"orders.channel\", SUM(\"orders.revenue\") FROM sales GROUP BY 1 ORDER BY 1",
            "SELECT metric_time__month, SUM(\"orders.revenue\") FROM sales GROUP BY 1 ORDER BY 1",
            "SELECT \"orders.channel\", SUM(\"orders.order_count\") FROM sales GROUP BY 1 ORDER BY 1",
            "SELECT metric_time__month, SUM(\"orders.order_count\") FROM sales GROUP BY 1 ORDER BY 1",
            "SELECT \"orders.channel\", SUM(\"orders.average_order_value\") FROM sales GROUP BY 1 ORDER BY 1",
            "SELECT metric_time__month, SUM(\"orders.average_order_value\") FROM sales GROUP BY 1 ORDER BY 1",
        ];
        let test_cases = [
            DevConcurrencyTestCase {
                description: "without a cache, each client opens the target at once",
                dev_arguments: &["--no-cache"],
                queries,
                expected_repeats: 2,
            },
            DevConcurrencyTestCase {
                description: "with a cache, the same queries at once read one answer each",
                dev_arguments: &[],
                queries,
                expected_repeats: 2,
            },
        ];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let alone_server = dev_server((&shop_root(), warehouse.path()), &["--no-cache"]);
            let alone_client = dev_client(&alone_server).await;
            let mut expected: Vec<String> = Vec::new();
            for query in test_case.queries {
                expected.push(dev_csv(&alone_client, query).await);
            }
            drop(alone_client);
            let _ = dev_output(alone_server);
            let server = dev_server((&shop_root(), warehouse.path()), test_case.dev_arguments);
            let mut answering: Vec<tokio::task::JoinHandle<String>> = Vec::new();
            for query in test_case.queries.repeat(test_case.expected_repeats) {
                let client: tokio_postgres::Client = dev_client(&server).await;
                answering.push(tokio::spawn(async move { dev_csv(&client, query).await }));
            }
            let mut together: Vec<String> = Vec::new();
            for answer in answering {
                together.push(answer.await.expect("the client finishes"));
            }
            assert_eq!(
                together,
                std::iter::repeat_n(expected.clone(), test_case.expected_repeats)
                    .flatten()
                    .collect::<Vec<String>>(),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_column_whose_type_changes_while_dev_runs_when_querying_then_it_asks_for_a_restart() {
    block_on(async {
        let test_cases = [DevTypeChangeTestCase {
            description: "order amounts rebuilt at a finer scale",
            sql: "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS \"orders.revenue\" \
                  FROM sales GROUP BY 1 ORDER BY 1",
            change: "CREATE OR REPLACE VIEW marts.fct_orders AS \
                     SELECT * REPLACE (CAST(net_amount AS DOUBLE) AS net_amount) FROM main_marts.fct_orders",
            expected_message: "restart sqlmetric dev",
        }];
        for test_case in test_cases {
            let warehouse = native_shop_warehouse();
            let server = dev_server((&shop_root(), warehouse.path()), &[]);
            let client = dev_client(&server).await;
            let _ = dev_csv(&client, test_case.sql).await;
            duckdb::Connection::open(warehouse.path().join("shop.duckdb"))
                .expect("the target opens for writing while dev runs")
                .execute_batch(test_case.change)
                .expect("change the column");
            let refused: String = client
                .simple_query(test_case.sql)
                .await
                .err()
                .and_then(|error| error.as_db_error().map(|error| error.message().to_owned()))
                .unwrap_or_default();
            assert!(
                refused.contains(test_case.expected_message),
                "{}: {refused}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_query_log_when_clients_send_statements_then_each_step_is_one_json_line() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let test_cases = [
            DevQueryLogTestCase {
                description: "a simple query is one simple line",
                simple_statements: &["SELECT 1 AS one"],
                prepared: &[],
                expected_lines: &[("simple", "SELECT 1 AS one", None)],
            },
            DevQueryLogTestCase {
                description: "a prepared query is a parse line, then an execute line with its parameters",
                simple_statements: &[],
                prepared: &[("SELECT $1::TEXT AS channel", Some("web"))],
                expected_lines: &[
                    ("parse", "SELECT $1::TEXT AS channel", None),
                    (
                        "execute",
                        "SELECT $1::TEXT AS channel",
                        Some(&[Some("web")]),
                    ),
                ],
            },
            DevQueryLogTestCase {
                description: "a NULL parameter is null, apart from the text 'NULL'",
                simple_statements: &[],
                prepared: &[("SELECT $1::TEXT AS channel", None)],
                expected_lines: &[
                    ("parse", "SELECT $1::TEXT AS channel", None),
                    ("execute", "SELECT $1::TEXT AS channel", Some(&[None])),
                ],
            },
            DevQueryLogTestCase {
                description: "a refused statement is logged before it is refused",
                simple_statements: &["CREATE TABLE copied AS SELECT 1"],
                prepared: &[],
                expected_lines: &[("simple", "CREATE TABLE copied AS SELECT 1", None)],
            },
        ];
        for test_case in test_cases {
            let log_dir = tempfile::tempdir().expect("log directory");
            let log_path = log_dir.path().join("queries.jsonl");
            let log_argument: String = format!("--log-queries={}", log_path.display());
            let server = dev_server((&shop_root(), warehouse.path()), &[&log_argument]);
            let client = dev_client(&server).await;
            for statement in test_case.simple_statements {
                let _ = client.simple_query(statement).await;
            }
            for (sql, param) in test_case.prepared {
                let _ = client.query(*sql, &[param]).await;
            }
            drop(client);
            let (stdout, _) = dev_output(server);
            #[cfg(unix)]
            assert_eq!(
                std::os::unix::fs::PermissionsExt::mode(
                    &std::fs::metadata(&log_path)
                        .expect("the query log")
                        .permissions()
                ) & 0o777,
                0o600,
                "{}: only its owner reads the query log",
                test_case.description
            );
            let lines: Vec<serde_json::Value> = std::fs::read_to_string(&log_path)
                .expect("the query log")
                .lines()
                .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
                .collect();
            let logged: Vec<serde_json::Value> = lines
                .iter()
                .map(|line| {
                    serde_json::json!({
                        "protocol": line["protocol"],
                        "sql": line["sql"],
                        "params": line["params"],
                    })
                })
                .collect();
            assert_eq!(
                logged,
                test_case
                    .expected_lines
                    .iter()
                    .map(|(protocol, sql, params)| {
                        serde_json::json!({ "protocol": protocol, "sql": sql, "params": params })
                    })
                    .collect::<Vec<serde_json::Value>>(),
                "{}",
                test_case.description
            );
            let clients: std::collections::BTreeSet<&str> = lines
                .iter()
                .filter_map(|line| line["client"].as_str())
                .collect();
            assert!(
                clients.len() == 1
                    && clients
                        .iter()
                        .all(|client| client.starts_with("127.0.0.1:")),
                "{}: every line names the one client's address: {clients:?}",
                test_case.description
            );
            assert!(
                stdout.contains(&format!(
                    "Logging each statement clients send to {}",
                    log_path.display()
                )),
                "{}: {stdout}",
                test_case.description
            );
        }
    });
}

#[test]
#[ignore = "needs Java and SQLMETRIC_PGJDBC_JAR; run with make test-drivers"]
fn given_metabases_driver_when_reading_the_catalog_then_dev_lists_the_views_and_their_columns() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "DatabaseMetaData.getTables lists the semantic views and nothing else",
            step: &["tables"],
            expected_csv: "\"TABLE_NAME\"\n\"finance\"\n\"merchandising\"\n\"sales\"\n\"web_funnel\"\n",
        },
        DevDriverCatalogTestCase {
            description: "DatabaseMetaData.getColumns gives each column of a view its warehouse type",
            step: &["columns", "web_funnel"],
            expected_csv: WEB_FUNNEL_COLUMNS,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            pgjdbc_csv(&server, test_case.step),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs Java and SQLMETRIC_PGJDBC_JAR; run with make test-drivers"]
fn given_metabases_driver_when_querying_dev_then_rows_match_sqlmetric_query() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverParityTestCase {
            description: "a plain Statement's aggregate by channel",
            step: &[
                "query",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
            ],
        },
        DevDriverParityTestCase {
            description: "a PreparedStatement's ? bound to a channel, over the extended protocol",
            step: &[
                "prepared",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales \
                 WHERE \"orders.channel\" = ? GROUP BY 1",
                "web",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
                "--where",
                "orders.channel = 'web'",
            ],
        },
        DevDriverParityTestCase {
            description: "a ratio and a count by month from another view",
            step: &[
                "query",
                "SELECT metric_time__month, MAX(conversion_rate) AS conversion_rate, \
                 SUM(\"sessions.visitors\") AS visitors FROM web_funnel GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "web_funnel",
                "--metrics",
                "conversion_rate,sessions.visitors",
                "--group-by",
                "metric_time__month",
            ],
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            csv_differences(
                &pgjdbc_csv(&server, test_case.step),
                &query_csv(&target, test_case.expected_as_query)
            ),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs SQLMETRIC_PYTHON with psycopg and SQLAlchemy; run with make test-drivers"]
fn given_supersets_driver_when_reading_the_catalog_then_dev_lists_the_views_and_their_columns() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "SQLAlchemy's inspect() lists the semantic views and nothing else",
            step: &["tables"],
            expected_csv: "\"table_name\"\n\"finance\"\n\"merchandising\"\n\"sales\"\n\"web_funnel\"\n",
        },
        DevDriverCatalogTestCase {
            description: "SQLAlchemy's inspect() gives each column of a view its warehouse type",
            step: &["columns", "web_funnel"],
            expected_csv: "\"name\",\"type\"\n\
                           \"metric_time__day\",\"TIMESTAMP\"\n\
                           \"metric_time__week\",\"TIMESTAMP\"\n\
                           \"metric_time__month\",\"TIMESTAMP\"\n\
                           \"metric_time__quarter\",\"TIMESTAMP\"\n\
                           \"metric_time__year\",\"TIMESTAMP\"\n\
                           \"conversion_rate\",\"DOUBLE PRECISION\"\n\
                           \"sessions.session_count\",\"NUMERIC\"\n\
                           \"sessions.visitors\",\"BIGINT\"\n",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            psycopg_csv(&server, test_case.step),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs SQLMETRIC_PYTHON with psycopg and SQLAlchemy; run with make test-drivers"]
fn given_supersets_driver_when_querying_dev_then_rows_match_sqlmetric_query() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverParityTestCase {
            description: "SQL sent through a SQLAlchemy connection, as SQL Lab sends it",
            step: &[
                "query",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
            ],
        },
        DevDriverParityTestCase {
            description: "psycopg's %s bound server-side to a channel, as a prepared statement",
            step: &[
                "prepared",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales \
                 WHERE \"orders.channel\" = %s GROUP BY 1",
                "web",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
                "--where",
                "orders.channel = 'web'",
            ],
        },
        DevDriverParityTestCase {
            description: "a ratio and a count by month from another view",
            step: &[
                "query",
                "SELECT metric_time__month, MAX(conversion_rate) AS conversion_rate, \
                 SUM(\"sessions.visitors\") AS visitors FROM web_funnel GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "web_funnel",
                "--metrics",
                "conversion_rate,sessions.visitors",
                "--group-by",
                "metric_time__month",
            ],
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            csv_differences(
                &psycopg_csv(&server, test_case.step),
                &query_csv(&target, test_case.expected_as_query)
            ),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs the .NET 10 SDK; run with make test-drivers"]
fn given_power_bis_driver_when_reading_the_catalog_then_dev_lists_the_views_and_their_columns() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "GetSchema(\"Tables\") connects, loading every type, and lists the semantic views and nothing else",
            step: &["tables"],
            expected_csv: "\"table_name\"\n\"finance\"\n\"merchandising\"\n\"sales\"\n\"web_funnel\"\n",
        },
        DevDriverCatalogTestCase {
            description: "GetSchema(\"Columns\") gives each column of a view its PostgreSQL type name",
            step: &["columns", "web_funnel"],
            expected_csv: "\"column_name\",\"data_type\"\n\
                           \"metric_time__day\",\"timestamp\"\n\
                           \"metric_time__week\",\"timestamp\"\n\
                           \"metric_time__month\",\"timestamp\"\n\
                           \"metric_time__quarter\",\"timestamp\"\n\
                           \"metric_time__year\",\"timestamp\"\n\
                           \"conversion_rate\",\"float8\"\n\
                           \"sessions.session_count\",\"numeric\"\n\
                           \"sessions.visitors\",\"int8\"\n",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            npgsql_csv(&server, test_case.step, "Etc/UTC"),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs the .NET 10 SDK; run with make test-drivers"]
fn given_power_bis_driver_when_querying_dev_then_rows_match_sqlmetric_query() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverParityTestCase {
            description: "an NpgsqlCommand's aggregate by channel",
            step: &[
                "query",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
            ],
        },
        DevDriverParityTestCase {
            description: "a prepared NpgsqlCommand's @p1 bound to a channel, over the extended protocol",
            step: &[
                "prepared",
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales \
                 WHERE \"orders.channel\" = @p1 GROUP BY 1",
                "web",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
                "--where",
                "orders.channel = 'web'",
            ],
        },
        DevDriverParityTestCase {
            description: "a ratio and a count by month from another view, its months read as DateTime",
            step: &[
                "query",
                "SELECT metric_time__month, MAX(conversion_rate) AS conversion_rate, \
                 SUM(\"sessions.visitors\") AS visitors FROM web_funnel GROUP BY 1",
            ],
            expected_as_query: &[
                "--view",
                "web_funnel",
                "--metrics",
                "conversion_rate,sessions.visitors",
                "--group-by",
                "metric_time__month",
            ],
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            csv_differences(
                &npgsql_csv(&server, test_case.step, "Etc/UTC"),
                &query_csv(&target, test_case.expected_as_query)
            ),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs the .NET 10 SDK; run with make test-drivers"]
fn given_power_bis_driver_when_reading_dates_outside_utc_then_it_shows_what_postgres_shows() {
    let warehouse = native_shop_warehouse();
    let project = project(&ProjectSource {
        edits: vec![
            ShopEdit {
                file: "semantic/sales.toml",
                from: "[semantic_model.order_items.dimensions]\n",
                to: "[semantic_model.order_items.dimensions]\n\
                     ordered_at_zoned = { type = \"time\", granularity = \"day\", \
                     expr = \"CAST(ordered_at AS TIMESTAMPTZ)\" }\n",
            },
            ShopEdit {
                file: "semantic/products.toml",
                from: "launched_at = { type = \"time\", granularity = \"day\" }\n",
                to: "launched_at = { type = \"time\", granularity = \"day\" }\n\
                     launch_date = { expr = \"launched_at\" }\n",
            },
            ShopEdit {
                file: "semantic/views.toml",
                from: "rls = [\"customer__region__region_name = @@CTX:region\"]\n",
                to: "rls = [\"customer__region__region_name = @@CTX:region\"]\n\n\
                     [semantic_view.launches]\n\
                     metrics = [\"order_items.units_sold\"]\n\
                     dimensions = [\"products.launch_date\", \"order_items.ordered_at_zoned\"]\n",
            },
        ],
        removed: Vec::new(),
    });
    let server = dev_server((project.path(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "PostgreSQL 17 sends a date and a timestamp with time zone, which Npgsql in \
                      New York shows as the date's midnight and 2024-01-01 00:00 UTC as \
                      2023-12-31 19:00",
            step: &[
                "query",
                "SELECT \"products.launch_date\", \"order_items.ordered_at_zoned\", \
             SUM(\"order_items.units_sold\") AS units FROM launches \
             WHERE \"products.launch_date\" = DATE '2023-06-10' GROUP BY 1, 2 ORDER BY 2 LIMIT 2",
            ],
            expected_csv: "\"products.launch_date\",\"order_items.ordered_at_zoned\",\"units\"\n\
                       \"2023-06-10 00:00:00\",\"2023-12-31 19:00:00\",\"1\"\n\
                       \"2023-06-10 00:00:00\",\"2024-01-11 19:00:00\",\"1\"\n",
        },
        DevDriverCatalogTestCase {
            description: "a set-returning function, whose statement dev plans as it parses it, reads its rows \
                      and a timestamp with time zone as PostgreSQL 17 sends them, which Npgsql in New York \
                      shows as 2023-12-31 19:00",
            step: &[
                "query",
                "SELECT generate_series(1, 2) AS n, TIMESTAMP '2024-01-01 00:00:00' AT TIME ZONE 'UTC' AS t",
            ],
            expected_csv: "\"n\",\"t\"\n\"1\",\"2023-12-31 19:00:00\"\n\"2\",\"2023-12-31 19:00:00\"\n",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            npgsql_csv(&server, test_case.step, "America/New_York"),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_the_queries_bi_tools_send_when_replayed_on_dev_then_each_keeps_its_recorded_outcome() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let test_cases = [DevReplayTestCase {
            description: "the catalog reads of Power BI, Excel, Tableau, Metabase, Superset, Sigma, \
                          DBeaver and others, from Cube's cubesql tests: a regression fails, and so \
                          does a fix whose better outcome is not recorded in the corpus",
            corpus: "cubesql.toml",
            expected_differences: &[],
        }];
        for test_case in test_cases {
            assert_eq!(
                replay_differences(&server, test_case.corpus).await,
                test_case.expected_differences,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_queries_postgres_answers_when_replayed_on_dev_then_each_keeps_its_recorded_outcome() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let test_cases = [DevReplayTestCase {
            description: "casts, date and time arithmetic, numeric and text functions, NULL ordering \
                          and pg_catalog lookups, each with PostgreSQL 17's rows as text: a regression \
                          fails, and so does a fix whose better outcome is not recorded in the corpus",
            corpus: "postgres.toml",
            expected_differences: &[],
        }];
        for test_case in test_cases {
            assert_eq!(
                differential_differences(&server, test_case.corpus).await,
                test_case.expected_differences,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
#[ignore = "needs psql on PATH; run with make test-drivers"]
fn given_psql_when_describing_dev_then_its_meta_commands_list_the_views_columns_and_functions() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "\\dt lists the semantic views and nothing else",
            step: &["\\dt"],
            expected_csv: "Schema,Name,Type,Owner\n\
                           public,finance,table,postgres\n\
                           public,merchandising,table,postgres\n\
                           public,sales,table,postgres\n\
                           public,web_funnel,table,postgres\n",
        },
        DevDriverCatalogTestCase {
            description: "\\dt+ adds each view's size, nothing stored, and no description",
            step: &["\\dt+ web_funnel"],
            expected_csv: "Schema,Name,Type,Owner,Persistence,Access method,Size,Description\n\
                           public,web_funnel,table,postgres,permanent,,0 bytes,\n",
        },
        DevDriverCatalogTestCase {
            description: "\\d gives each column of a view its warehouse type",
            step: &["\\d web_funnel"],
            expected_csv: "Column,Type,Collation,Nullable,Default\n\
                           metric_time__day,timestamp without time zone,,,\n\
                           metric_time__week,timestamp without time zone,,,\n\
                           metric_time__month,timestamp without time zone,,,\n\
                           metric_time__quarter,timestamp without time zone,,,\n\
                           metric_time__year,timestamp without time zone,,,\n\
                           conversion_rate,double precision,,,\n\
                           sessions.session_count,numeric,,,\n\
                           sessions.visitors,bigint,,,\n",
        },
        DevDriverCatalogTestCase {
            description: "\\dT lists no types of the project's own, and \\dn its one schema",
            step: &["\\dT", "\\dn"],
            expected_csv: "Schema,Name,Description\nName,Owner\npublic,pg_database_owner\n",
        },
        DevDriverCatalogTestCase {
            description: "\\l, which psql 17 reads with the columns of the server version dev reports, \
                          lists dev's database beside PostgreSQL's, and \\du the bootstrap superuser",
            step: &["\\l", "\\du"],
            expected_csv: "Name,Owner,Encoding,Locale Provider,Collate,Ctype,Locale,ICU Rules,Access privileges\n\
                           postgres,postgres,UTF8,libc,C,C,,,\n\
                           sqlmetric,postgres,UTF8,libc,C,C,,,\n\
                           template0,postgres,UTF8,libc,C,C,,,\"=c/postgres\npostgres=CTc/postgres\"\n\
                           template1,postgres,UTF8,libc,C,C,,,\"=c/postgres\npostgres=CTc/postgres\"\n\
                           Role name,Attributes\n\
                           postgres,\"Superuser, Create role, Create DB, Replication, Bypass RLS\"\n",
        },
        DevDriverCatalogTestCase {
            description: "\\df writes each function's result and arguments as PostgreSQL 17 does: \
                          defaults, OUT arguments, quoted types and ordered-set aggregates",
            step: &[
                "\\df json_populate_record",
                "\\df pg_get_keywords",
                "\\df rank",
                "\\df ts_debug",
            ],
            expected_csv: "Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,json_populate_record,anyelement,\"base anyelement, from_json json, use_json_as_text boolean DEFAULT false\",func\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,pg_get_keywords,SETOF record,\"OUT word text, OUT catcode \"\"char\"\", OUT barelabel boolean, OUT catdesc text, OUT baredesc text\",func\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,rank,bigint,,window\n\
                           pg_catalog,rank,bigint,\"VARIADIC \"\"any\"\" ORDER BY VARIADIC \"\"any\"\"\",agg\n\
                           Schema,Name,Result data type,Argument data types,Type\n\
                           pg_catalog,ts_debug,SETOF record,\"config regconfig, document text, OUT alias text, OUT description text, OUT token text, OUT dictionaries regdictionary[], OUT dictionary regdictionary, OUT lexemes text[]\",func\n\
                           pg_catalog,ts_debug,SETOF record,\"document text, OUT alias text, OUT description text, OUT token text, OUT dictionaries regdictionary[], OUT dictionary regdictionary, OUT lexemes text[]\",func\n",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            psql_csv(&server, &(test_case.step.join("\n") + "\n")),
            test_case.expected_csv,
            "{}",
            test_case.description
        );
    }
}

#[test]
#[ignore = "needs psql on PATH; run with make test-drivers"]
fn given_psql_when_querying_dev_then_rows_match_sqlmetric_query() {
    let warehouse = native_shop_warehouse();
    let target: String = format!(
        "--target={}",
        warehouse.path().join("shop.duckdb").display()
    );
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverParityTestCase {
            description: "a query psql sends whole, over the simple protocol",
            step: &[
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales GROUP BY 1;",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
            ],
        },
        DevDriverParityTestCase {
            description: "psql's \\bind, a parameter bound over the extended protocol",
            step: &[
                "SELECT \"orders.channel\", SUM(\"orders.revenue\") AS revenue FROM sales \
                 WHERE \"orders.channel\" = $1 GROUP BY 1 \\bind web \\g",
            ],
            expected_as_query: &[
                "--view",
                "sales",
                "--metrics",
                "orders.revenue",
                "--group-by",
                "orders.channel",
                "--where",
                "orders.channel = 'web'",
            ],
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            csv_differences(
                &psql_csv(&server, &(test_case.step.join("\n") + "\n")),
                &query_csv(&target, test_case.expected_as_query)
            ),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}
