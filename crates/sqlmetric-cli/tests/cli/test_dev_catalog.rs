//! `sqlmetric dev`'s answers to the catalog functions and types BI tools read information_schema with, from Cube's cubesql corpus: `format()`, `_pg_expandarray`, `_pg_truetypid`, the type functions and the domain types, as PostgreSQL 17 answers them, or refused where dev would write another value.

use tokio_postgres::types::Type;

use crate::helpers::{block_on, dev_client, dev_csv, dev_server, native_shop_warehouse, shop_root};
use crate::test_types::{DevCatalogAnswerTestCase, DevRefusalTestCase};

#[test]
fn given_the_catalog_functions_bi_tools_call_when_sent_to_dev_then_each_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "format() quotes identifiers and literals as PostgreSQL 17 does, as Metabase builds qualified names with it",
                sql: "SELECT format('%s|%I|%L|%%', 'a b', 'Mixed Name', 'it''s') AS f, \
                      format('%I.%I', 'public', 'orders') AS qualified, format('%L', NULL) AS null_literal",
                expected_csv: "\"f\",\"qualified\",\"null_literal\"\n\"a b|\"\"Mixed Name\"\"|'it''s'|%\",\"public.orders\",\"NULL\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "format() writes booleans as PostgreSQL 17 does, t and f",
                sql: "SELECT format('%s|%L|%s', true, false, NULL::boolean) AS f",
                expected_csv: "\"f\"\n\"t|'f'|\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "_pg_expandarray's fields, read as (row).field with the field's name folded to lower case unless quoted, give each element with its position from one, as PostgreSQL 17 does",
                sql: "SELECT (information_schema._pg_expandarray(array[10, 20])).x AS x, \
                      (information_schema._pg_expandarray(array[10, 20])).N AS n",
                expected_csv: "\"x\",\"n\"\n\"10\",\"1\"\n\"20\",\"2\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "_pg_truetypid and _pg_truetypmod answer NULL for a type row an outer join leaves empty, as PostgreSQL 17's strict functions do",
                sql: "SELECT a.attname, information_schema._pg_truetypid(a.*, t.*) AS tid, \
                      information_schema._pg_truetypmod(a.*, t.*) AS tmod \
                      FROM pg_catalog.pg_attribute a LEFT JOIN pg_catalog.pg_type t \
                      ON t.oid = a.atttypid AND t.typname = 'none' WHERE a.attrelid = 2601 AND a.attnum = 1",
                expected_csv: "\"attname\",\"tid\",\"tmod\"\n\"oid\",,\n",
            },
            DevCatalogAnswerTestCase {
                description: "information_schema's type functions read a numeric(10,2), an integer, a timestamp, a timestamptz(3) and a double precision as PostgreSQL 17 does",
                sql: "SELECT information_schema._pg_numeric_precision(1700, 655366) AS np, \
                      information_schema._pg_numeric_scale(1700, 655366) AS ns, \
                      information_schema._pg_numeric_precision(23, -1) AS ip, \
                      information_schema._pg_numeric_scale(23, -1) AS iscale, \
                      information_schema._pg_datetime_precision(1114, -1) AS dp, \
                      information_schema._pg_datetime_precision(1184, 3) AS dp3, \
                      information_schema._pg_numeric_precision(701, -1) AS fp",
                expected_csv: "\"np\",\"ns\",\"ip\",\"iscale\",\"dp\",\"dp3\",\"fp\"\n\"10\",\"2\",\"32\",\"0\",\"6\",\"3\",\"53\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "information_schema's domain types read as their base types, so a cardinal_number adds and a sql_identifier concatenates, and a view's columns are neither identities nor generated",
                sql: "SELECT 3::information_schema.cardinal_number + 1 AS n, \
                      'x'::information_schema.sql_identifier || 'y' AS s, \
                      c.ordinal_position * 2 AS twice, c.is_identity, c.is_generated \
                      FROM information_schema.columns c WHERE c.table_name = 'sales' ORDER BY c.ordinal_position LIMIT 1",
                expected_csv: "\"n\",\"s\",\"twice\",\"is_identity\",\"is_generated\"\n\"4\",\"xy\",\"2\",\"NO\",\"NEVER\"\n",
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
        let expanded: tokio_postgres::Statement = client
            .prepare(
                "SELECT (information_schema._pg_expandarray(indkey)).x AS x \
                 FROM pg_catalog.pg_index WHERE indexrelid = 2837",
            )
            .await
            .expect("an index's key columns expand");
        assert_eq!(
            expanded.columns()[0].type_(),
            &Type::INT2,
            "_pg_expandarray's elements of an indkey are smallints, as PostgreSQL 17 types them"
        );
    });
}

#[test]
fn given_a_catalog_function_dev_would_answer_otherwise_when_sent_then_dev_refuses_it() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "format() of a float beside a call only DataFusion answers, which PostgreSQL 17 writes as 1.5 and DataFusion would write otherwise",
                statement: "SELECT format('%s', 1.5::float8), inet_server_addr()",
                expected_code: "0A000",
                expected_message: "sqlmetric dev's format() takes text, integer, boolean and numeric arguments; PostgreSQL writes a double precision differently",
            },
            DevRefusalTestCase {
                description: "format() of a regclass beside a call only DataFusion answers, which PostgreSQL 17 writes as pg_class where dev holds the oid",
                statement: "SELECT format('%s', 'pg_class'::regclass), inet_server_addr()",
                expected_code: "0A000",
                expected_message: "sqlmetric dev's format() takes text, integer, boolean and numeric arguments; PostgreSQL writes a regclass as the name it reads",
            },
            DevRefusalTestCase {
                description: "information_schema's time_stamp keeps hundredths of a second, which dev holds no timestamp to",
                statement: "SELECT now()::information_schema.time_stamp",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not hold information_schema.time_stamp, a timestamp with time zone to hundredths of a second",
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
