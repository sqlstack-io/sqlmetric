//! `sqlmetric dev`'s correlated scalar subqueries that compare the outer row other than by equality, which DataFusion does not decorrelate: answered as PostgreSQL 17 answers them, or refused, never answered NULL in its place.

use crate::helpers::{
    block_on, dev_client, dev_csv, dev_server, native_shop_warehouse, on_the_fallback, shop_root,
};
use crate::test_types::{DevCatalogAnswerTestCase, DevRefusalTestCase};

#[test]
fn given_a_subquery_comparing_the_outer_row_by_a_condition_when_one_row_is_left_then_dev_answers_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers, over pg_am's four columns: oid (typlen 4), amname (64), amhandler (4) and amtype (1).
        let test_cases = [DevCatalogAnswerTestCase {
            description: "a condition on the outer row beside an equality answers the row where it holds, NULL where it does not (amtype), where it is NULL (amname, by nullif) and where no row is left",
            sql: "SELECT a.attnum, \
                  (SELECT t.typname FROM pg_catalog.pg_type t WHERE t.oid = a.atttypid AND t.typlen > nullif(a.attnum, 2)) AS wide, \
                  (SELECT t.typlen FROM pg_catalog.pg_type t WHERE t.typname = a.attname || '_none' AND t.typlen > a.attnum) AS none \
                  FROM pg_catalog.pg_attribute a WHERE a.attrelid = 2601 AND a.attnum > 0 ORDER BY a.attnum",
            expected_csv: "\"attnum\",\"wide\",\"none\"\n\"1\",\"oid\",\n\"2\",,\n\"3\",\"regproc\",\n\"4\",,\n",
        }];
        for test_case in test_cases {
            assert_eq!(
                dev_csv(&client, test_case.sql).await,
                test_case.expected_csv,
                "{}",
                test_case.description
            );
        }
        let many: tokio_postgres::Error = client
            .simple_query(
                "SELECT (SELECT t.typname FROM pg_catalog.pg_type t WHERE t.typlen = a.attlen AND t.typname > a.attname) AS many \
                 FROM pg_catalog.pg_attribute a WHERE a.attrelid = 2601 AND a.attnum = 1",
            )
            .await
            .expect_err("a key that leaves more than one row fails, as PostgreSQL fails it");
        assert_eq!(
            many.as_db_error()
                .map(|error| (error.code().code(), error.message())),
            Some((
                "21000",
                "more than one row returned by a subquery used as an expression"
            )),
            "the engine runs the subquery per outer row, so it fails as PostgreSQL fails it"
        );
    });
}

#[test]
fn given_a_correlated_exists_in_the_select_list_when_sent_then_dev_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers over its own catalog: pg_am has 4 columns and pg_index no unique index over several columns, as Excel's and Google Sheets' catalog reads ask inside a CASE.
        let test_cases = [DevCatalogAnswerTestCase {
            description: "an EXISTS and a NOT EXISTS in one select list, each beside an equality on the outer row and another condition, answer true and false per row",
            sql: "SELECT c.relname, \
                  exists(SELECT 1 FROM pg_catalog.pg_attribute a WHERE a.attrelid = c.oid AND a.attnum > 20) AS wide, \
                  CASE WHEN NOT exists(SELECT 1 FROM pg_catalog.pg_index i \
                       WHERE i.indrelid = c.oid AND i.indisunique AND i.indnatts > 1) THEN 'single' ELSE 'multi' END AS keys \
                  FROM pg_catalog.pg_class c \
                  WHERE c.relname IN ('pg_class', 'pg_am', 'pg_type', 'pg_index', 'pg_attribute') ORDER BY 1",
            expected_csv: "\"relname\",\"wide\",\"keys\"\n\"pg_am\",\"f\",\"single\"\n\"pg_attribute\",\"t\",\"multi\"\n\
                           \"pg_class\",\"t\",\"multi\"\n\"pg_index\",\"t\",\"single\"\n\"pg_type\",\"t\",\"multi\"\n",
        }];
        for test_case in test_cases {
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
fn given_a_subquery_comparing_the_outer_row_by_a_range_or_a_count_when_sent_then_dev_answers_as_postgres_17()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // The engine runs a subquery per outer row, so a count, or a range beside no equality or beside the key's own equality, answers as PostgreSQL 17 answers over dev's catalog, whose namespaces after pg_catalog (oid 11) are pg_toast, public and information_schema.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a count over the outer row's later namespaces",
                sql: "SELECT (SELECT count(*) FROM pg_catalog.pg_namespace n WHERE n.oid > c.relnamespace) AS n \
                      FROM pg_catalog.pg_class c WHERE c.relname = 'pg_am'",
                expected_csv: "\"n\"\n\"3\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a range on the outer row beside no equality",
                sql: "SELECT (SELECT n.nspname FROM pg_catalog.pg_namespace n \
                      WHERE n.oid >= c.relnamespace AND n.oid <= c.relnamespace) AS ranged \
                      FROM pg_catalog.pg_class c WHERE c.relname = 'pg_am'",
                expected_csv: "\"ranged\"\n\"pg_catalog\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a range on the key's own column beside its equality",
                sql: "SELECT (SELECT n.nspname FROM pg_catalog.pg_namespace n \
                      WHERE n.oid = c.relnamespace AND n.oid <= c.relnamespace) AS bounded \
                      FROM pg_catalog.pg_class c WHERE c.relname = 'pg_am'",
                expected_csv: "\"bounded\"\n\"pg_catalog\"\n",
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
    });
}

#[test]
fn given_a_subquery_comparing_the_outer_row_by_a_condition_dev_cannot_move_when_sent_then_dev_refuses_it()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // A statement only the fallback answers goes to DataFusion, which never moves a condition beside no equality, so dev refuses it rather than risk a wrong answer.
        let test_cases = [DevRefusalTestCase {
            description: "the greatest column name before a constraint's name",
            statement: concat!(
                "SELECT (SELECT max(a.attname) FROM pg_catalog.pg_attribute a \
                            WHERE a.attrelid = c.conrelid AND a.attname < c.conname) AS m \
                            FROM pg_catalog.pg_constraint c WHERE c.conname = 'pg_proc_proname_args_nsp_index' AND ",
                on_the_fallback!()
            ),
            expected_code: "0A000",
            expected_message: "sqlmetric dev cannot answer a scalar subquery that compares the outer row other than by equality, as by a.attname < outer_ref(c.conname); this statement is refused",
        }];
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
