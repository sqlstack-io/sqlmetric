//! `sqlmetric dev`'s per-connection state: a client's `statement_timeout`, the settings `current_setting` reads, its time zone, its cursors, and its transaction once a statement fails.

use crate::helpers::{
    block_on, cpu_over_next_second, dev_address, dev_client, dev_client_with, dev_csv, dev_server,
    messages_csv, native_shop_warehouse, shop_root,
};
/// Two statements reading the transaction clock, one without FROM and one over pg_namespace, with the pause between them.
const CLOCK_READING: &str = "SELECT now() AS t, current_date AS d, statement_timestamp() AS s";
const CLOCK_READING_FROM: &str =
    "SELECT now() AS t, current_date AS d, statement_timestamp() AS s FROM pg_namespace LIMIT 1";
const CLOCK_PAUSE_MILLIS: u64 = 200;
/// The pause before a statement reads `'now'`, longer than the second its answer may lag.
const IDLE_MILLIS: u64 = 1_500;

use crate::test_types::{
    DevClockTestCase, DevCursorTestCase, DevDiscardTestCase, DevFailedTransactionTestCase,
    DevFreshClockTestCase, DevPreparedRefusalTestCase, DevPreparedSettingTestCase,
    DevRefusalTestCase, DevSessionSettingTestCase, DevStreamedPortalTestCase, DevTimeoutTestCase,
    DevTransactionSettingTestCase,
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
                .simple_query(&format!("BEGIN; SAVEPOINT a; {}; COMMIT", test_case.sql))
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
                sql: "SELECT count(*) FROM generate_series(1, 300000) AS a JOIN generate_series(1, 30) AS b ON a.a % 30 = b.b - 1",
                expected_code: "57014",
                expected_message: "canceling statement due to statement timeout",
            },
            DevTimeoutTestCase {
                description: "a query streaming rows for seconds is cancelled while its rows stream",
                sql: "SELECT a.a FROM generate_series(1, 300000) AS a JOIN generate_series(1, 30) AS b ON a.a % 30 = b.b - 1",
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
            let busy: f64 = cpu_over_next_second(server.child.id());
            assert!(
                busy < 0.5,
                "{}: once cancelled, dev stops computing the statement, but spent {busy}s of CPU in the second after",
                test_case.description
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
fn given_an_answer_seconds_long_to_compute_when_a_portal_fetches_its_first_rows_then_dev_sends_them_before_computing_the_rest()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let mut client = dev_client(&server).await;
        let test_cases = [DevStreamedPortalTestCase {
            description: "a join computing for seconds sends its first ten rows as soon as they are computed",
            sql: "SELECT a.a FROM generate_series(1, 300000) AS a JOIN generate_series(1, 30) AS b ON a.a % 30 = b.b - 1",
            expected_first: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        }];
        for test_case in test_cases {
            let transaction: tokio_postgres::Transaction<'_> =
                client.transaction().await.expect("a transaction starts");
            let portal: tokio_postgres::Portal = transaction
                .bind(test_case.sql, &[])
                .await
                .expect(test_case.description);
            let started: std::time::Instant = std::time::Instant::now();
            let first: Vec<i32> = transaction
                .query_portal(&portal, 10)
                .await
                .expect(test_case.description)
                .iter()
                .map(|row| row.get(0))
                .collect();
            let elapsed: std::time::Duration = started.elapsed();
            assert_eq!(
                first, test_case.expected_first,
                "{}: the portal's first rows",
                test_case.description
            );
            assert!(
                elapsed < std::time::Duration::from_secs(1),
                "{}: sent as the engine computes them, not once the whole answer is, but took {elapsed:?}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_setting_changed_earlier_in_a_message_when_current_setting_reads_it_then_dev_answers_the_new_value()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers.
        let test_cases = [
            DevSessionSettingTestCase {
                description: "the default, in a column PostgreSQL names current_setting",
                sql: "SELECT current_setting('search_path')",
                expected_csv: "\"current_setting\"\n\"\"\"$user\"\", public\"\n",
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
                expected_csv: "\"path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevSessionSettingTestCase {
                description: "a SET to DEFAULT after a SET restores the default",
                sql: "SET search_path = 'analytics'; SET search_path TO DEFAULT; SELECT current_setting('search_path') AS path",
                expected_csv: "\"path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevSessionSettingTestCase {
                description: "two unnamed calls, each named current_setting, as PostgreSQL 17 names them",
                sql: "SELECT current_setting('search_path'), current_setting('search_path', true)",
                expected_csv: "\"current_setting\",\"current_setting\"\n\"\"\"$user\"\", public\",\"\"\"$user\"\", public\"\n",
            },
            DevSessionSettingTestCase {
                description: "a setting named by a column, read as each row runs",
                sql: "SET search_path = 'analytics'; SELECT current_setting(name) AS value FROM (VALUES ('search_path'), ('server_version_num')) v(name)",
                expected_csv: "\"value\"\n\"analytics\"\n\"170012\"\n",
            },
            DevSessionSettingTestCase {
                description: "statement_timeout as SHOW writes it, in the largest unit dividing it, and 0 once reset",
                sql: "SET statement_timeout = 90000; SELECT current_setting('statement_timeout') AS set_to; RESET statement_timeout; SELECT current_setting('statement_timeout') AS reset_to",
                expected_csv: "\"set_to\"\n\"90s\"\n\"0\"\n",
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
                description: "SHOW DateStyle answers under the setting's own name, ISO, MDY until set",
                sql: "SHOW DateStyle",
                expected_csv: "\"DateStyle\"\n\"ISO, MDY\"\n",
            },
            DevSessionSettingTestCase {
                description: "a DateStyle word alone keeps the other part, and both are written as PostgreSQL writes them",
                sql: "SET DateStyle = 'us'; SHOW DateStyle",
                expected_csv: "\"DateStyle\"\n\"ISO, MDY\"\n",
            },
            DevSessionSettingTestCase {
                description: "a statement_timeout in microseconds is rounded to whole milliseconds",
                sql: "SET statement_timeout = '1500us'; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"2ms\"\n",
            },
            DevSessionSettingTestCase {
                description: "a statement_timeout is shown in the largest unit dividing it, read with spaces and a fraction",
                sql: "SET statement_timeout = ' 1.5 min '; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"90s\"\n",
            },
            DevSessionSettingTestCase {
                description: "a statement_timeout read as C's strtol reads it, octal after a leading 0",
                sql: "SET statement_timeout = '010'; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"8ms\"\n",
            },
            DevSessionSettingTestCase {
                description: "a statement_timeout read as C's strtol reads it, hex after 0x",
                sql: "SET statement_timeout = '0x10'; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"16ms\"\n",
            },
            DevSessionSettingTestCase {
                description: "a DateStyle word starting euro orders days first, as check_datestyle reads it",
                sql: "SET DateStyle = 'europe'; SHOW DateStyle",
                expected_csv: "\"DateStyle\"\n\"ISO, DMY\"\n",
            },
            DevSessionSettingTestCase {
                description: "a statement_timeout without a unit is in milliseconds",
                sql: "SET statement_timeout = 36000000; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"10h\"\n",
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
        // PostgreSQL 17's answers.
        let test_cases = [
            DevPreparedSettingTestCase {
                description: "before any SET, the default",
                setup: "SELECT 1",
                expected_value: "\"$user\", public",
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
                expected_value: "\"$user\", public",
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
                description: "a statement prepared before DEALLOCATE ALL, which forgets it, as PostgreSQL 17's 26000",
                statement: "SELECT 1 AS one",
                setup: "DEALLOCATE ALL",
                expected_code: "26000",
            },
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
                description: "a setting named by a column beside a call dev does not answer",
                statement: "SELECT current_setting(name), inet_client_addr() FROM (VALUES ('search_path')) v(name)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not answer this statement yet",
            },
            DevRefusalTestCase {
                description: "a SET of a kept setting to an expression, refused rather than answered without effect",
                statement: "SET search_path = 1 + 1",
                expected_code: "42601",
                expected_message: "syntax error at or near \"+\"",
            },
            DevRefusalTestCase {
                description: "a statement_timeout in a unit PostgreSQL does not have",
                statement: "SET statement_timeout = '5 parsecs'",
                expected_code: "22023",
                expected_message: "invalid value for parameter \"statement_timeout\": \"5 parsecs\"",
            },
            DevRefusalTestCase {
                description: "a statement_timeout with a character of several bytes after its number",
                statement: "SET statement_timeout = '5€'",
                expected_code: "22023",
                expected_message: "invalid value for parameter \"statement_timeout\": \"5€\"",
            },
            DevRefusalTestCase {
                description: "a negative statement_timeout",
                statement: "SET statement_timeout = -1",
                expected_code: "22023",
                expected_message: "-1 ms is outside the valid range for parameter \"statement_timeout\" (0 ms .. 2147483647 ms)",
            },
            DevRefusalTestCase {
                description: "a DateStyle naming two output styles",
                statement: "SET DateStyle = 'German, ISO'",
                expected_code: "22023",
                expected_message: "invalid value for parameter \"DateStyle\": \"German, ISO\"",
            },
            DevRefusalTestCase {
                description: "a DateStyle word PostgreSQL does not know",
                statement: "SET DateStyle = 'nonsense'",
                expected_code: "22023",
                expected_message: "invalid value for parameter \"DateStyle\": \"nonsense\"",
            },
            DevRefusalTestCase {
                description: "a date written after DateStyle moves off ISO, which dev does not write",
                statement: "SET DateStyle = 'sql, dmy'; SELECT date '2024-01-02' AS d",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not answer this statement yet",
            },
            DevRefusalTestCase {
                description: "DEALLOCATE of a statement never prepared",
                statement: "SET DateStyle = 'iso, mdy'; DEALLOCATE nosuch",
                expected_code: "26000",
                expected_message: "prepared statement \"nosuch\" does not exist",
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
        // PostgreSQL 17's answers: within BEGIN and COMMIT, now() and current_date keep the transaction's start, whether a statement reads no relation or pg_namespace; outside a block, each message starts a transaction of its own. statement_timestamp() moves on with each message either way.
        let test_cases = [
            DevClockTestCase {
                description: "in one block, a statement without FROM then one over pg_namespace",
                opening: "BEGIN",
                first: CLOCK_READING,
                second: CLOCK_READING_FROM,
                expected_same_start: true,
            },
            DevClockTestCase {
                description: "in one block, a statement over pg_namespace then one without FROM",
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
                description: "a cursor writing a float as text, alone or inside an array, is refused, since PostgreSQL writes its digits at each FETCH",
                statements: &[
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT (0.1::float8 + 0.2)::text AS t",
                    "ROLLBACK",
                    "BEGIN",
                    "DECLARE c CURSOR FOR SELECT ARRAY[0.1::float8 + 0.2]::text[] AS t",
                    "ROLLBACK",
                ],
                expected_answers: &["", "ERROR 0A000", "", "", "ERROR 0A000", ""],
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
                description: "DISCARD ALL closes a held cursor and resets a setting; inside a block, explicit or implicit, it is refused with 25001, and the other forms run anywhere",
                statements: &[
                    "BEGIN",
                    "DECLARE c CURSOR WITH HOLD FOR SELECT 1 AS x",
                    "COMMIT",
                    "SET search_path = 'analytics'",
                    "DISCARD ALL",
                    "FETCH 1 FROM c",
                    "SHOW search_path",
                    "BEGIN",
                    "DISCARD ALL",
                    "ROLLBACK",
                    "DISCARD ALL; SELECT 1",
                    "BEGIN",
                    "DISCARD PLANS",
                    "DISCARD SEQUENCES",
                    "DISCARD TEMPORARY",
                    "COMMIT",
                ],
                expected_answers: &[
                    "",
                    "",
                    "",
                    "",
                    "",
                    "ERROR 34000",
                    "\"search_path\"\n\"\"\"$user\"\", public\"\n",
                    "",
                    "ERROR 25001",
                    "",
                    "ERROR 25001",
                    "",
                    "",
                    "",
                    "",
                    "",
                ],
            },
            DevCursorTestCase {
                description: "an unquoted name is folded to lower case",
                statements: &[
                    "BEGIN",
                    "DECLARE MyCur CURSOR FOR SELECT 1 AS a",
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

#[test]
fn given_settings_changed_in_a_transaction_block_when_it_or_a_savepoint_ends_then_dev_keeps_them_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers, recorded from it over psql.
        let test_cases = [
            DevTransactionSettingTestCase {
                description: "SET LOCAL applies inside its block",
                parameters: "",
                sql: "BEGIN; SET LOCAL search_path = pg_toast; SHOW search_path",
                expected_csv: "\"search_path\"\n\"pg_toast\"\n",
            },
            DevTransactionSettingTestCase {
                description: "COMMIT ends a SET LOCAL",
                parameters: "",
                sql: "BEGIN; SET LOCAL search_path = pg_toast; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevTransactionSettingTestCase {
                description: "ROLLBACK undoes a SET in its block",
                parameters: "",
                sql: "BEGIN; SET search_path = pg_toast; ROLLBACK; SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevTransactionSettingTestCase {
                description: "ROLLBACK TO a savepoint restores the setting it was set under",
                parameters: "",
                sql: "SET search_path = pg_toast; BEGIN; SAVEPOINT s; SET search_path = public; ROLLBACK TO s; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"pg_toast\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a SET after a SET LOCAL of the same setting outlasts the block",
                parameters: "",
                sql: "BEGIN; SET LOCAL search_path = a; SET search_path = b; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"b\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a SET LOCAL after a SET ends at COMMIT, back to the SET's value",
                parameters: "",
                sql: "BEGIN; SET search_path = b; SET LOCAL search_path = a; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"b\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a released savepoint's SET still rolls back with its block",
                parameters: "",
                sql: "BEGIN; SAVEPOINT s; SET search_path = b; RELEASE s; ROLLBACK; SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a released savepoint's SET is kept by COMMIT",
                parameters: "",
                sql: "BEGIN; SAVEPOINT s; SET search_path = b; RELEASE s; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"b\"\n",
            },
            DevTransactionSettingTestCase {
                description: "ROLLBACK TO keeps a SET LOCAL from before the savepoint, which COMMIT then ends",
                parameters: "",
                sql: "BEGIN; SET LOCAL search_path = a; SAVEPOINT s; SET search_path = b; ROLLBACK TO s; COMMIT; SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevTransactionSettingTestCase {
                description: "SET LOCAL in a simple query of several statements lasts until it ends, as in PostgreSQL's implicit block",
                parameters: "",
                sql: "SET LOCAL search_path = a; SHOW search_path",
                expected_csv: "\"search_path\"\n\"a\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a simple query after COMMIT runs in a new implicit block",
                parameters: "",
                sql: "BEGIN; SET LOCAL search_path = a; COMMIT; SET LOCAL search_path = b; SHOW search_path",
                expected_csv: "\"search_path\"\n\"b\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a repeated savepoint name returns to the latest, and once released to the earlier one",
                parameters: "",
                sql: "BEGIN; SET extra_float_digits = 0; SAVEPOINT s; SET extra_float_digits = 2; SAVEPOINT s; SET extra_float_digits = 3; ROLLBACK TO s; RELEASE s; ROLLBACK TO s; SHOW extra_float_digits",
                expected_csv: "\"extra_float_digits\"\n\"0\"\n",
            },
            DevTransactionSettingTestCase {
                description: "an unquoted savepoint name is kept in lower case",
                parameters: "",
                sql: "BEGIN; SAVEPOINT S; SET search_path = b; ROLLBACK TO s; SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            },
            DevTransactionSettingTestCase {
                description: "COMMIT ends a SET LOCAL statement_timeout",
                parameters: "",
                sql: "BEGIN; SET LOCAL statement_timeout = 5000; COMMIT; SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"0\"\n",
            },
            DevTransactionSettingTestCase {
                description: "ROLLBACK ends a SET LOCAL time zone",
                parameters: "",
                sql: "BEGIN; SET LOCAL TIME ZONE 'Asia/Tokyo'; ROLLBACK; SHOW TimeZone",
                expected_csv: "\"TimeZone\"\n\"Etc/UTC\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a setting in the options startup parameter applies, and RESET returns to it",
                parameters: "options='-c search_path=pg_toast'",
                sql: "SET search_path = public; RESET search_path; SHOW search_path",
                expected_csv: "\"search_path\"\n\"pg_toast\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a setting the options give twice keeps its last value",
                parameters: "options='-c search_path=a -c search_path=b'",
                sql: "SHOW search_path",
                expected_csv: "\"search_path\"\n\"b\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a setting given as its own startup parameter wins over the options",
                parameters: "application_name=probe options='--application-name=opt -c extra_float_digits=3'",
                sql: "SELECT current_setting('application_name') AS app, current_setting('extra_float_digits') AS digits",
                expected_csv: "\"app\",\"digits\"\n\"probe\",\"3\"\n",
            },
            DevTransactionSettingTestCase {
                description: "a backslash keeps a space in an option's value",
                parameters: r"options='-capplication_name=a\\ b'",
                sql: "SELECT current_setting('application_name') AS app",
                expected_csv: "\"app\"\n\"a b\"\n",
            },
        ];
        for test_case in test_cases {
            let client = dev_client_with(&server, test_case.parameters).await;
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
        let client = dev_client(&server).await;
        client
            .simple_query("BEGIN; SET TIME ZONE 'Asia/Tokyo'")
            .await
            .expect("the block starts");
        client
            .simple_query("SELECT 1/0")
            .await
            .expect_err("a division by zero fails the block");
        client
            .simple_query("COMMIT")
            .await
            .expect("COMMIT ends the failed block");
        assert_eq!(
            dev_csv(&client, "SHOW TimeZone").await,
            "\"TimeZone\"\n\"Etc/UTC\"\n",
            "COMMIT of a failed block rolls its settings back"
        );
        // Each message after the one that changes settings, as PostgreSQL 17 answers it.
        let messages: [(&str, &str, &str, &str); 4] = [
            (
                "a SET LOCAL sent alone changes nothing",
                "SET LOCAL search_path = a",
                "SHOW search_path",
                "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            ),
            (
                "an implicit block's SET LOCAL ends with its message, and its SET stays",
                "SET LOCAL search_path = a; SET extra_float_digits = 3",
                "SELECT current_setting('search_path') AS path, current_setting('extra_float_digits') AS digits",
                "\"path\",\"digits\"\n\"\"\"$user\"\", public\",\"3\"\n",
            ),
            (
                "a failed implicit block rolls its SET back",
                "SET search_path = x; SELECT 1/0",
                "SHOW search_path",
                "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            ),
            (
                "a row failing after a statement's first stops the implicit block before the statements after it run",
                "SELECT 1/(g-2) FROM generate_series(1,3) g; SET search_path = x",
                "SHOW search_path",
                "\"search_path\"\n\"\"\"$user\"\", public\"\n",
            ),
        ];
        for (description, change, read, expected_csv) in messages {
            let client = dev_client(&server).await;
            let _answer: Result<_, tokio_postgres::Error> = client.simple_query(change).await;
            assert_eq!(dev_csv(&client, read).await, expected_csv, "{description}");
        }
        let client = dev_client(&server).await;
        client
            .simple_query("BEGIN; SELECT 1/0")
            .await
            .expect_err("a division by zero fails the block the same message began");
        let refused: Option<String> = client
            .simple_query("SET LOCAL statement_timeout = '9s'")
            .await
            .err()
            .as_ref()
            .and_then(tokio_postgres::Error::as_db_error)
            .map(|error| error.code().code().to_owned());
        assert_eq!(
            refused.as_deref(),
            Some("25P02"),
            "a block that failed in the message that began it stays failed, as in PostgreSQL 17"
        );
    });
}

#[test]
fn given_settings_and_a_prepared_statement_when_discard_all_runs_by_the_extended_protocol_then_dev_resets_them_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's answers, recorded from it over psql: each setting back to the value given on connecting, else its default, and the prepared statement gone.
        let test_cases = [
            DevDiscardTestCase {
                description: "a setting given on connecting returns to that value, another to its default",
                parameters: "application_name=probe",
                setup: &[
                    "SET application_name = 'changed'",
                    "SET DateStyle = 'SQL, DMY'",
                ],
                read: "SELECT current_setting('application_name') AS app, current_setting('DateStyle') AS style",
                expected_csv: "\"app\",\"style\"\n\"probe\",\"ISO, MDY\"\n",
                expected_prepared_code: "26000",
            },
            DevDiscardTestCase {
                description: "search_path returns to its default",
                parameters: "",
                setup: &["SET search_path = 'analytics'"],
                read: "SHOW search_path",
                expected_csv: "\"search_path\"\n\"\"\"$user\"\", public\"\n",
                expected_prepared_code: "26000",
            },
            DevDiscardTestCase {
                description: "statement_timeout returns to its default",
                parameters: "",
                setup: &["SET statement_timeout = '5s'"],
                read: "SHOW statement_timeout",
                expected_csv: "\"statement_timeout\"\n\"0\"\n",
                expected_prepared_code: "26000",
            },
        ];
        for test_case in test_cases {
            let client = dev_client_with(&server, test_case.parameters).await;
            for statement in test_case.setup {
                client
                    .simple_query(statement)
                    .await
                    .expect(test_case.description);
            }
            let prepared: tokio_postgres::Statement = client
                .prepare("SELECT 2 AS two")
                .await
                .expect(test_case.description);
            client
                .execute("DISCARD ALL", &[])
                .await
                .expect(test_case.description);
            assert_eq!(
                dev_csv(&client, test_case.read).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
            let refused = client.query(&prepared, &[]).await.err();
            assert_eq!(
                refused
                    .as_ref()
                    .and_then(tokio_postgres::Error::as_db_error)
                    .map(|error| error.code().code()),
                Some(test_case.expected_prepared_code),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_savepoint_statement_outside_a_block_or_naming_no_savepoint_when_sent_then_dev_refuses_it_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's errors, recorded from it over psql.
        let test_cases = [
            DevRefusalTestCase {
                description: "SAVEPOINT outside a block",
                statement: "SAVEPOINT s",
                expected_code: "25P01",
                expected_message: "SAVEPOINT can only be used in transaction blocks",
            },
            DevRefusalTestCase {
                description: "RELEASE outside a block",
                statement: "RELEASE s",
                expected_code: "25P01",
                expected_message: "RELEASE SAVEPOINT can only be used in transaction blocks",
            },
            DevRefusalTestCase {
                description: "ROLLBACK TO outside a block",
                statement: "ROLLBACK TO s",
                expected_code: "25P01",
                expected_message: "ROLLBACK TO SAVEPOINT can only be used in transaction blocks",
            },
            DevRefusalTestCase {
                description: "SAVEPOINT in a simple query's implicit block",
                statement: "SAVEPOINT s; SELECT 1",
                expected_code: "25P01",
                expected_message: "SAVEPOINT can only be used in transaction blocks",
            },
            DevRefusalTestCase {
                description: "RELEASE of a savepoint never set",
                statement: "BEGIN; RELEASE nope",
                expected_code: "3B001",
                expected_message: "savepoint \"nope\" does not exist",
            },
            DevRefusalTestCase {
                description: "ROLLBACK TO a quoted name in another case than the one set",
                statement: "BEGIN; SAVEPOINT \"S\"; ROLLBACK TO s",
                expected_code: "3B001",
                expected_message: "savepoint \"s\" does not exist",
            },
        ];
        for test_case in test_cases {
            let client = dev_client(&server).await;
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
fn given_a_startup_setting_dev_cannot_read_when_a_client_connects_then_dev_refuses_the_connection_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        // PostgreSQL 17's FATAL answers, recorded with psql and PGOPTIONS; each case's statement is the client's connection options.
        let test_cases = [
            DevRefusalTestCase {
                description: "a -c switch without a value",
                statement: "options='-c statement_timeout'",
                expected_code: "42601",
                expected_message: "-c statement_timeout requires a value",
            },
            DevRefusalTestCase {
                description: "a long-form setting without a value, named as the client wrote it",
                statement: "options='--search-path'",
                expected_code: "42601",
                expected_message: "--search-path requires a value",
            },
            DevRefusalTestCase {
                description: "a statement_timeout that is no duration",
                statement: "options='-c statement_timeout=bogus'",
                expected_code: "22023",
                expected_message: "invalid value for parameter \"statement_timeout\": \"bogus\"",
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = tokio_postgres::connect(
                &format!("{} {}", dev_address(&server), test_case.statement),
                tokio_postgres::NoTls,
            )
            .await
            .map(|_| ())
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
