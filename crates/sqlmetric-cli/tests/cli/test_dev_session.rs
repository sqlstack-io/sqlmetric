//! `sqlmetric dev`'s per-connection state: a client's `statement_timeout`, and its transaction once a statement fails.

use crate::helpers::{block_on, dev_client, dev_server, native_shop_warehouse, shop_root};
use crate::test_types::{DevFailedTransactionTestCase, DevTimeoutTestCase};

#[test]
fn given_a_failed_transaction_when_a_statement_follows_then_dev_refuses_it_as_postgres_does() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers, recorded from it over both protocols.
        let test_cases = [DevFailedTransactionTestCase {
            description: "a query after an error in a transaction",
            sql: "SELECT 1",
            expected_code: "25P02",
            expected_message: "current transaction is aborted, commands ignored until end of transaction block",
        }];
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
                sql: "SELECT count(*) FROM generate_series(1, 300000000)",
                expected_code: "57014",
                expected_message: "canceling statement due to statement timeout",
            },
            DevTimeoutTestCase {
                description: "a query streaming rows for seconds is cancelled while its rows stream",
                sql: "SELECT * FROM generate_series(1, 300000000) AS g",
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
