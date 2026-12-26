//! `sqlmetric dev`'s per-connection state: a client's `statement_timeout`, the settings `current_setting` reads, its time zone, its cursors, and its transaction once a statement fails.

use crate::helpers::{
    block_on, dev_client, dev_client_with, dev_csv, dev_server, messages_csv,
    native_shop_warehouse, on_the_fallback, shop_root,
};
/// A statement reading the transaction clock, answered by the engine, and the same answered by DataFusion, with the pause between two of them.
const CLOCK_READING: &str = "SELECT now() AS t, current_date AS d, statement_timestamp() AS s";
const CLOCK_READING_FROM: &str =
    "SELECT now() AS t, current_date AS d, statement_timestamp() AS s FROM pg_namespace LIMIT 1";
const CLOCK_PAUSE_MILLIS: u64 = 200;
/// The pause before a statement reads `'now'`, longer than the second its answer may lag.
const IDLE_MILLIS: u64 = 1_500;

use crate::test_types::{
    DevClockTestCase, DevCursorTestCase, DevFailedTransactionTestCase, DevFreshClockTestCase,
    DevPreparedRefusalTestCase, DevPreparedSettingTestCase, DevRefusalTestCase,
    DevSessionSettingTestCase, DevTimeoutTestCase,
};

#[test]
fn given_a_failed_transaction_when_a_statement_follows_then_dev_refuses_it_as_postgres_does() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers, recorded from it over both protocols.
        let test_cases = [
            DevFailedTransactionTestCase {
                description: "a query after an error in a transaction",
                sql: "SELECT 1",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
            DevFailedTransactionTestCase {
                description: "a SET of a connection setting, which the settings hook would otherwise apply (CHI-3156)",
                sql: "SET datestyle = 'ISO'",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
            DevFailedTransactionTestCase {
                description: "a SHOW, which the settings hook would otherwise answer (CHI-3156)",
                sql: "SHOW datestyle",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
            DevFailedTransactionTestCase {
                description: "a RESET of a connection setting (CHI-3156)",
                sql: "RESET datestyle",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
            DevFailedTransactionTestCase {
                description: "a SAVEPOINT, which the guard would otherwise refuse with its own 0A000 (CHI-3156)",
                sql: "SAVEPOINT a",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
            DevFailedTransactionTestCase {
                description: "a RELEASE SAVEPOINT (CHI-3156)",
                sql: "RELEASE SAVEPOINT a",
                expected_code: "25P02",
                expected_message: "current transaction is aborted, commands ignored until end of transaction block",
            },
        ];
        for test_case in test_cases {
            client
                .simple_query("BEGIN")
                .await
                .expect("a transaction starts");
            client
                .simple_query("SELECT 1/0")
                .await
                .expect_err("a division by zero fails the transaction");
            let simple = client.simple_query(test_case.sql).await.err();
            let extended = client.query(test_case.sql, &[]).await.err();
            assert_eq!(
                [simple, extended].map(|refused: Option<tokio_postgres::Error>| {
                    refused
                        .as_ref()
                        .and_then(tokio_postgres::Error::as_db_error)
                        .map(|error| (error.code().code().to_owned(), error.message().to_owned()))
                }),
                [test_case.expected_code, test_case.expected_code].map(|code: &str| Some((
                    code.to_owned(),
                    test_case.expected_message.to_owned()
                ))),
                "{}, over the simple and the extended protocol",
                test_case.description
            );
            client
                .simple_query("COMMIT")
                .await
                .expect("COMMIT ends the failed transaction");
            client
                .simple_query(test_case.sql)
                .await
                .unwrap_or_else(|_| {
                    panic!(
                        "{}: answered once the transaction ends",
                        test_case.description
                    )
                });
        }
    });
}

#[test]
fn given_a_statement_timeout_when_a_query_outlasts_it_then_dev_cancels_it_as_postgres_does() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        client
            .simple_query("SET statement_timeout = '50ms'")
            .await
            .expect("the timeout is set");
        let test_cases = [
            DevTimeoutTestCase {
                description: "an aggregate computing for seconds before its one row is cancelled as PostgreSQL cancels it",
                sql: "SELECT count(*) FROM generate_series(1, 10000000) AS a, generate_series(1, 30) AS b",
                expected_code: "57014",
                expected_message: "canceling statement due to statement timeout",
            },
            DevTimeoutTestCase {
                description: "a query streaming rows for seconds is cancelled while its rows stream",
                sql: "SELECT a.a FROM generate_series(1, 10000000) AS a, generate_series(1, 30) AS b",
                expected_code: "57014",
                expected_message: "canceling statement due to statement timeout",
            },
        ];
        for test_case in test_cases {
            let started: std::time::Instant = std::time::Instant::now();
            let simple: tokio_postgres::Error = client
                .simple_query(test_case.sql)
                .await
                .expect_err(test_case.description);
            let prepared: tokio_postgres::Error = client
                .query(test_case.sql, &[])
                .await
                .expect_err(test_case.description);
            assert_eq!(
                [&simple, &prepared].map(|error: &tokio_postgres::Error| {
                    error
                        .as_db_error()
                        .map(|error| (error.code().code(), error.message()))
                }),
                [Some((test_case.expected_code, test_case.expected_message)); 2],
                "{}, over the simple and the extended protocol",
                test_case.description
            );
            assert!(
                started.elapsed() < std::time::Duration::from_secs(3),
                "{}: cancelled near the 50ms timeout over both protocols, not run to its end, but took {:?}",
                test_case.description,
                started.elapsed()
            );
        }
        let mut client = client;
        client
            .simple_query("SET statement_timeout = '1s'")
            .await
            .expect("the timeout is set");
        let transaction: tokio_postgres::Transaction<'_> =
            client.transaction().await.expect("a transaction starts");
        let portal: tokio_postgres::Portal = transaction
            .bind("SELECT * FROM generate_series(1, 100) AS g", &[])
            .await
            .expect("a portal is bound");
        let mut batches: Vec<usize> = Vec::new();
        for _ in 0..2 {
            batches.push(
                transaction
                    .query_portal(&portal, 10)
                    .await
                    .expect("each batch of a portal read in batches is answered")
                    .len(),
            );
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
        }
        assert_eq!(
            batches,
            [10, 10],
            "a portal read in batches, pausing longer than the timeout between them, has each batch timed alone, as PostgreSQL times each Execute"
        );
        transaction.commit().await.expect("the transaction commits");
        let answered: Vec<tokio_postgres::Row> = client
            .query("SELECT 1::int4 AS one", &[])
            .await
            .expect("the connection answers after a cancelled statement");
        assert_eq!(answered[0].get::<_, i32>("one"), 1);
    });
}

#[test]
fn given_a_setting_changed_earlier_in_a_message_when_current_setting_reads_it_then_dev_answers_the_new_value()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers, but for the default: dev's search path is public, as SHOW answers it.
        let test_cases = [
            DevSessionSettingTestCase {
                description: "the default, in a column PostgreSQL names current_setting",
                sql: "SELECT current_setting('search_path')",
                expected_csv: "\"current_setting\"\n\"public\"\n",
            },
            DevSessionSettingTestCase {
                description: "a SET earlier in the same message, by any case of the name and with missing_ok",
                sql: "SET search_path = 'analytics'; SELECT current_setting('Search_Path', true) AS path",
                expected_csv: "\"path\"\n\"analytics\"\n",
            },
            DevSessionSettingTestCase {
                description: "a SET of a list, shown joined as PostgreSQL shows it",
                sql: "SET search_path TO analytics, public; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"analytics, public\"\n",
            },
            DevSessionSettingTestCase {
                description: "each name of the list quoted as quote_identifier writes it, however it was written",
                sql: "SET search_path = 'MySchema', \"$user\", Abc, 'select'; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"\"\"MySchema\"\", \"\"$user\"\", abc, \"\"select\"\"\"\n",
            },
            DevSessionSettingTestCase {
                description: "a boolean keyword in the list, quoted as the reserved word it is",
                sql: "SET search_path = true; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"\"\"true\"\"\"\n",
            },
            DevSessionSettingTestCase {
                description: "a RESET after a SET restores the default",
                sql: "SET search_path = 'analytics'; RESET search_path; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"public\"\n",
            },
            DevSessionSettingTestCase {
                description: "a SET to DEFAULT after a SET restores the default",
                sql: "SET search_path = 'analytics'; SET search_path TO DEFAULT; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"public\"\n",
            },
            DevSessionSettingTestCase {
                description: "two unnamed calls, each named current_setting, as PostgreSQL 17 names them",
                sql: "SELECT current_setting('search_path'), current_setting('search_path', true)",
                expected_csv: "\"current_setting\",\"current_setting\"\n\"public\",\"public\"\n",
            },
            DevSessionSettingTestCase {
                description: "a setting named by a column, read as each row runs",
                sql: "SET search_path = 'analytics'; SELECT current_setting(name) AS value FROM (VALUES ('search_path'), ('server_version_num')) v(name)",
                expected_csv: "\"value\"\n\"analytics\"\n\"170012\"\n",
            },
            DevSessionSettingTestCase {
                description: "a cursor's query reads the setting as it stands when the cursor is declared",
                sql: "BEGIN; SET search_path = 'analytics'; DECLARE c CURSOR FOR SELECT current_setting('search_path') AS path; FETCH 1 FROM c",
                expected_csv: "\"path\"\n\"analytics\"\n",
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_setting_the_client_gave_on_connecting_when_it_is_set_and_reset_then_dev_answers_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers for a client connecting with application_name=probe.
        let test_cases = [
            DevSessionSettingTestCase {
                description: "a RESET restores the value given on connecting, not the server's default",
                sql: "SET application_name = 'changed'; RESET application_name; SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"probe\"\n",
            },
            DevSessionSettingTestCase {
                description: "a SET to DEFAULT restores the value given on connecting",
                sql: "SET application_name = 'changed'; SET application_name TO DEFAULT; SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"probe\"\n",
            },
            DevSessionSettingTestCase {
                description: "an unquoted name is kept in lower case",
                sql: "SET application_name = MixedCase; SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"mixedcase\"\n",
            },
            DevSessionSettingTestCase {
                description: "a quoted name is kept without its quotes",
                sql: "SET application_name = \"Quoted\"; SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"Quoted\"\n",
            },
            DevSessionSettingTestCase {
                description: "an unquoted DateStyle is shown in upper case, as pgjdbc requires its report to start with ISO",
                sql: "SET DateStyle = iso, mdy; SELECT current_setting('DateStyle') AS style",
                expected_csv: "\"style\"\n\"ISO, MDY\"\n",
            },
            DevSessionSettingTestCase {
                description: "a boolean is kept as its text",
                sql: "SET application_name = true; SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"true\"\n",
            },
        ];
        for test_case in test_cases {
            let client = dev_client_with(&server, "application_name=probe").await;
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_setting_changed_between_runs_of_a_prepared_statement_when_it_runs_again_then_dev_answers_the_new_value()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let prepared: tokio_postgres::Statement = client
            .prepare("SELECT current_setting('search_path') AS path")
            .await
            .expect("the statement is prepared");
        // PostgreSQL 17's answers, but for the default: dev's search path is public, as SHOW answers it.
        let test_cases = [
            DevPreparedSettingTestCase {
                description: "before any SET, the default",
                setup: "SELECT 1",
                expected_value: "public",
            },
            DevPreparedSettingTestCase {
                description: "after a SET",
                setup: "SET search_path = 'analytics'",
                expected_value: "analytics",
            },
            DevPreparedSettingTestCase {
                description: "after a SET of a list",
                setup: "SET search_path TO analytics, public",
                expected_value: "analytics, public",
            },
            DevPreparedSettingTestCase {
                description: "after a RESET, the default again",
                setup: "RESET search_path",
                expected_value: "public",
            },
        ];
        for test_case in test_cases {
            client
                .simple_query(test_case.setup)
                .await
                .expect("the setting is changed");
            let value: String = client
                .query_one(&prepared, &[])
                .await
                .expect("the prepared statement runs")
                .get(0);
            assert_eq!(value, test_case.expected_value, "{}", test_case.description);
        }
    });
}

#[test]
fn given_a_setting_changed_after_a_statement_is_prepared_when_dev_cannot_answer_in_it_then_dev_refuses_the_next_run()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17 answers these in the new setting (05/03/2024, New York's local time), which the engine does not compute with, so dev refuses rather than answer in the old one.
        let test_cases = [
            DevPreparedRefusalTestCase {
                description: "a date after DateStyle moves off ISO",
                statement: "SELECT DATE '2024-03-05' AS d",
                setup: "SET datestyle = 'SQL, DMY'",
                expected_code: "0A000",
            },
            DevPreparedRefusalTestCase {
                description: "localtimestamp after SET timezone to a zone the engine does not read",
                statement: "SELECT localtimestamp AS t",
                setup: "SET timezone = 'EST5EDT'",
                expected_code: "0A000",
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
            let prepared: tokio_postgres::Statement = client
                .prepare(test_case.statement)
                .await
                .expect("the statement is prepared");
            client
                .simple_query(test_case.setup)
                .await
                .expect("the setting is changed");
            let error = client
                .query(&prepared, &[])
                .await
                .expect_err(test_case.description);
            assert_eq!(
                error.as_db_error().map(|error| error.code().code()),
                Some(test_case.expected_code),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_an_idle_connection_when_a_statement_reads_now_as_a_literal_then_dev_reads_it_at_parse_as_postgres_17_does()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17 reads 'now' when it parses the statement, in a transaction of its own, not at the previous message.
        let test_cases = [
            DevFreshClockTestCase {
                description: "'now' as a timestamptz",
                statement: "SELECT now() - 'now'::timestamptz < interval '1 second' AS fresh",
                expected_fresh: true,
            },
            DevFreshClockTestCase {
                description: "'now' as a timestamp",
                statement: "SELECT localtimestamp - 'now'::timestamp < interval '1 second' AS fresh",
                expected_fresh: true,
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
            dev_csv(&client, "SELECT 1").await;
            tokio::time::sleep(std::time::Duration::from_millis(IDLE_MILLIS)).await;
            let fresh: bool = client
                .query_one(test_case.statement, &[])
                .await
                .expect(test_case.description)
                .get(0);
            assert_eq!(fresh, test_case.expected_fresh, "{}", test_case.description);
        }
    });
}

#[test]
fn given_a_setting_dev_cannot_read_or_keep_when_sent_then_dev_refuses_it() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "a setting named by a column beside a call only DataFusion answers, which dev cannot read before the rows run",
                statement: "SELECT current_setting(name), inet_server_addr() FROM (VALUES ('search_path')) v(name)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev reads a setting only when current_setting names it, as by current_setting('search_path'), not by v.name; this statement is refused",
            },
            DevRefusalTestCase {
                description: "a SET of a kept setting to an expression, refused rather than answered without effect",
                statement: "SET search_path = 1 + 1",
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot read the value given to search_path in SET search_path = 1 + 1; this statement is refused",
            },
            DevRefusalTestCase {
                description: "current_time, a time with time zone, which DataFusion would answer as a time without its offset",
                statement: "SELECT current_time FROM pg_namespace LIMIT 1",
                expected_code: "0A000",
                expected_message: "sqlmetric dev has no time with time zone type, which current_time answers; this statement is refused. Use now() or localtime instead",
            },
            DevRefusalTestCase {
                description: "RESET ALL, which dev does not apply",
                statement: "RESET ALL",
                expected_code: "0A000",
                expected_message: "sqlmetric dev answers only queries over semantic views; this statement is refused",
            },
            DevRefusalTestCase {
                description: "FETCH 0 reads the cursor's current row again, which dev keeps none of, so it would read every row left; last, since it leaves the transaction failed",
                statement: "BEGIN; DECLARE c CURSOR FOR SELECT * FROM (VALUES (1), (2)) t(x); FETCH 1 FROM c; FETCH 0 FROM c",
                expected_code: "0A000",
                expected_message: "sqlmetric dev keeps no current row of a cursor, so FETCH 0, which reads it again, is refused",
            },
            DevRefusalTestCase {
                description: "FETCH 0 of a cursor that does not exist, which PostgreSQL 17 reports as missing first",
                statement: "ROLLBACK; BEGIN; FETCH 0 FROM nosuch",
                expected_code: "34000",
                expected_message: "cursor \"nosuch\" does not exist",
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .simple_query(test_case.statement)
                .await
                .expect_err(test_case.description);
            assert_eq!(
                error
                    .as_db_error()
                    .map(|error| (error.code().code(), error.message())),
                Some((test_case.expected_code, test_case.expected_message)),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_session_time_zone_other_than_utc_when_datafusion_answers_a_query_reading_a_timestamptz_then_dev_refuses_it()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17 answers this at New York's midnight; DataFusion, which answers the regular expression the engine leaves to it, would answer in UTC.
        let test_cases = [DevRefusalTestCase {
            description: "a date cast to timestamptz beside a regular expression",
            statement: concat!(
                "SELECT DATE '2026-12-23'::timestamptz AS t WHERE ",
                on_the_fallback!()
            ),
            expected_code: "0A000",
            expected_message: "sqlmetric dev answers timestamp with time zone values in UTC only, and this session's TimeZone is America/New_York; this statement is refused. SET TIME ZONE 'UTC' to run it",
        }];
        let client = dev_client(&server).await;
        client
            .simple_query("SET TIME ZONE 'America/New_York'")
            .await
            .expect("dev keeps the session's time zone");
        for test_case in test_cases {
            let simple = client
                .simple_query(test_case.statement)
                .await
                .expect_err(test_case.description);
            let prepared = client
                .query(test_case.statement, &[])
                .await
                .expect_err(test_case.description);
            let refusals: Vec<Option<(&str, &str)>> = [&simple, &prepared]
                .into_iter()
                .map(|error: &tokio_postgres::Error| {
                    error
                        .as_db_error()
                        .map(|error| (error.code().code(), error.message()))
                })
                .collect();
            assert_eq!(
                refusals,
                vec![Some((test_case.expected_code, test_case.expected_message)); 2],
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_session_time_zone_other_than_utc_when_queried_then_dev_answers_in_that_zone_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers: a timestamptz at New York's midnight, and values no time zone changes.
        let test_cases = [
            DevSessionSettingTestCase {
                description: "a date cast to timestamptz",
                sql: "SET TIME ZONE 'America/New_York'; SELECT DATE '2026-12-23'::timestamptz AS t",
                expected_csv: "\"t\"\n\"2026-12-23 00:00:00-05\"\n",
            },
            DevSessionSettingTestCase {
                description: "date_trunc of a date, a timestamptz",
                sql: "SET TIME ZONE 'America/New_York'; SELECT date_trunc('month', DATE '2026-12-23') AS m",
                expected_csv: "\"m\"\n\"2026-12-01 00:00:00-05\"\n",
            },
            DevSessionSettingTestCase {
                description: "EXTRACT of a timestamptz",
                sql: "SET TIME ZONE 'America/New_York'; SELECT EXTRACT(hour FROM TIMESTAMPTZ '2026-12-23 12:00:00+00') AS h",
                expected_csv: "\"h\"\n\"7\"\n",
            },
            DevSessionSettingTestCase {
                description: "a query reading no timestamptz",
                sql: "SET TIME ZONE 'America/New_York'; SELECT 1 AS one, DATE '2026-12-23' AS d, TIMESTAMP '2026-12-23 07:00:01.5'::text AS t",
                expected_csv: "\"one\",\"d\",\"t\"\n\"1\",\"2026-12-23\",\"2026-12-23 07:00:01.5\"\n",
            },
            DevSessionSettingTestCase {
                description: "a timestamptz once the session is back in UTC",
                sql: "SET TIME ZONE 'America/New_York'; SET TIME ZONE 'UTC'; SELECT DATE '2026-12-23'::timestamptz AS t",
                expected_csv: "\"t\"\n\"2026-12-23 00:00:00+00\"\n",
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_two_statements_in_one_transaction_when_each_reads_now_then_dev_answers_the_transaction_start_as_postgres_17_does()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers: within BEGIN and COMMIT, now() and current_date keep the transaction's start, whether the engine answers a statement (no FROM) or DataFusion does (FROM pg_namespace); outside a block, each message starts a transaction of its own. statement_timestamp() moves on with each message either way.
        let test_cases = [
            DevClockTestCase {
                description: "in one block, the engine then DataFusion",
                opening: "BEGIN",
                first: CLOCK_READING,
                second: CLOCK_READING_FROM,
                expected_same_start: true,
            },
            DevClockTestCase {
                description: "in one block, DataFusion then the engine",
                opening: "BEGIN",
                first: CLOCK_READING_FROM,
                second: CLOCK_READING,
                expected_same_start: true,
            },
            DevClockTestCase {
                description: "outside a block, two messages",
                opening: "SELECT 1",
                first: CLOCK_READING,
                second: CLOCK_READING_FROM,
                expected_same_start: false,
            },
        ];
        let fields = |csv: String| -> Vec<String> {
            csv.lines()
                .nth(1)
                .map(|row: &str| row.split(',').map(str::to_owned).collect())
                .unwrap_or_default()
        };
        for test_case in test_cases {
            let client = dev_client(&server).await;
            dev_csv(&client, test_case.opening).await;
            let first: Vec<String> = fields(dev_csv(&client, test_case.first).await);
            tokio::time::sleep(std::time::Duration::from_millis(CLOCK_PAUSE_MILLIS)).await;
            let second: Vec<String> = fields(dev_csv(&client, test_case.second).await);
            assert_eq!(
                (first[..2] == second[..2], first[2] == second[2]),
                (test_case.expected_same_start, false),
                "{}: now() and current_date kept, then statement_timestamp() kept",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_cursor_over_rows_the_engine_answers_when_fetched_and_closed_then_dev_answers_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers, recorded from it with psql, each statement its own message.
        let test_cases = [
            DevCursorTestCase {
                description: "each FETCH form reads on from the last, and a second CLOSE finds no cursor",
                statements: &[
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT x, x * 1.5 AS y FROM (VALUES (1), (2), (3), (4)) t(x) ORDER BY x DESC",
                    "FETCH c",
                    "FETCH 2 c",
                    "FETCH ALL IN c",
                    "CLOSE c",
                    "CLOSE c",
                    "ROLLBACK",
                ],
                expected_answers: &[
                    "",
                    "",
                    "\"x\",\"y\"\n\"4\",\"6.0\"\n",
                    "\"x\",\"y\"\n\"3\",\"4.5\"\n\"2\",\"3.0\"\n",
                    "\"x\",\"y\"\n\"1\",\"1.5\"\n",
                    "",
                    "ERROR 34000",
                    "",
                ],
            },
            DevCursorTestCase {
                description: "a quoted name keeps its case, and CLOSE ALL closes every cursor",
                statements: &[
                    "BEGIN",
                    "DECLARE \"Mixed\" CURSOR WITH HOLD FOR SELECT 'a' || 'b' AS ab",
                    "DECLARE other CURSOR FOR SELECT 1 AS one",
                    "FETCH FORWARD 5 FROM \"Mixed\"",
                    "CLOSE ALL",
                    "FETCH other",
                    "ROLLBACK",
                ],
                expected_answers: &["", "", "", "\"ab\"\n\"ab\"\n", "", "ERROR 34000", ""],
            },
            DevCursorTestCase {
                description: "a cursor's floats are rounded for extra_float_digits as it stands at FETCH, not at DECLARE",
                statements: &[
                    "SET extra_float_digits = 0",
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT 4 / 3.0::float8 AS f",
                    "SET extra_float_digits = 3",
                    "FETCH 1 FROM c",
                    "ROLLBACK",
                ],
                expected_answers: &["", "", "", "", "\"f\"\n\"1.3333333333333333\"\n", ""],
            },
            DevCursorTestCase {
                description: "a cursor's query fails only at a FETCH, so one closed unread commits",
                statements: &[
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT 1 / (typlen - 4) AS y FROM pg_type WHERE typname = 'int4'",
                    "CLOSE c",
                    "DECLARE d CURSOR FOR SELECT 1 / (typlen - 4) AS y FROM pg_type WHERE typname = 'int4'",
                    "FETCH 1 FROM d",
                    "ROLLBACK",
                ],
                expected_answers: &["", "", "", "", "ERROR 22012", ""],
            },
            DevCursorTestCase {
                description: "a constant that fails to fold fails the DECLARE, as PostgreSQL's planner folds it",
                statements: &[
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT 1 / 0 AS y FROM (VALUES (1)) v(x)",
                    "ROLLBACK",
                ],
                expected_answers: &["", "ERROR 22012", ""],
            },
            DevCursorTestCase {
                description: "an unquoted name is folded to lower case on the fallback as on the engine",
                statements: &[
                    "BEGIN",
                    concat!(
                        "DECLARE MyCur CURSOR FOR SELECT 1 AS a WHERE ",
                        on_the_fallback!()
                    ),
                    "FETCH 1 FROM MyCur",
                    "FETCH 1 FROM mycur",
                    "ROLLBACK",
                ],
                expected_answers: &["", "", "\"a\"\n\"1\"\n", "\"a\"\n", ""],
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
            let mut answered: Vec<String> = Vec::with_capacity(test_case.statements.len());
            for statement in test_case.statements {
                let answer: Result<Vec<tokio_postgres::SimpleQueryMessage>, tokio_postgres::Error> =
                    client.simple_query(statement).await;
                answered.push(answer.as_deref().map_or_else(
                    |error: &tokio_postgres::Error| {
                        format!(
                            "ERROR {}",
                            error
                                .as_db_error()
                                .map_or("none", |error| error.code().code())
                        )
                    },
                    messages_csv,
                ));
            }
            assert_eq!(
                answered, test_case.expected_answers,
                "{}",
                test_case.description
            );
        }
    });
}
