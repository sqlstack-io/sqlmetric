//! `sqlmetric dev`'s arithmetic and dates as PostgreSQL 17 answers them: `numeric` division and `avg` at PostgreSQL's scale for each row, in text and binary, refused rather than rounded beyond what dev holds; dates and timestamps with intervals, `EXTRACT` and `timestamptz`.

use tokio_postgres::types::Type;

use crate::helpers::{
    block_on, dev_client, dev_csv, dev_server, native_shop_warehouse, npgsql_csv, pgjdbc_csv,
    shop_root,
};
use crate::test_types::{
    DevBinaryTestCase, DevCatalogAnswerTestCase, DevDriverCatalogTestCase, DevRefusalTestCase,
    WireBytes,
};

#[test]
fn given_numeric_division_and_avg_when_queried_then_dev_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a numeric divided by an integer has at least 16 significant digits, and two integers divide as integers",
                sql: "SELECT 7.0 / 2 AS num_div, 7 / 2 AS int_div, -7 / 2 AS neg_div",
                expected_csv: "\"num_div\",\"int_div\",\"neg_div\"\n\"3.5000000000000000\",\"3\",\"-3\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "each row of one column has its own scale, by its operands' magnitudes, through ORDER BY",
                sql: "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (-7.0, 2, 3)) AS v(n, d, o) ORDER BY o",
                expected_csv: "\"q\"\n\"1.5000000000000000\"\n\"33333.333333333333\"\n\"-3.5000000000000000\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a conversion rate four groups of digits apart needs 24 places, and a 1e-12 ratio 32",
                sql: "SELECT 5 / 100000.0 AS rate, 1 / 1000000000000.0 AS tiny",
                expected_csv: "\"rate\",\"tiny\"\n\"0.000050000000000000000000\",\"0.00000000000100000000000000000000\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "avg of integers is their sum divided by their count, NULLs skipped, and round keeps the places it is asked for",
                sql: "SELECT avg(x) AS a, round(avg(x), 2) AS r, sum(x) AS s, count(x) AS c FROM (VALUES (1), (2), (NULL)) AS v(x)",
                expected_csv: "\"a\",\"r\",\"s\",\"c\"\n\"1.5000000000000000\",\"1.50\",\"3\",\"2\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a quotient keeps PostgreSQL's value through multiplication, comparison and grouping by its avg",
                sql: "SELECT (100000.0 / 3) * 3 AS back, 100000.0 / 3 = 33333.333333333333 AS eq, 7.0 / 2 > 3 AS gt, round(7.0 / 3, 4) AS r4",
                expected_csv: "\"back\",\"eq\",\"gt\",\"r4\"\n\"99999.999999999999\",\"t\",\"t\",\"2.3333\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "avg(DISTINCT) averages each value once",
                sql: "SELECT avg(DISTINCT x) AS d, avg(x) AS a FROM (VALUES (1), (1), (2)) AS v(x)",
                expected_csv: "\"d\",\"a\"\n\"1.5000000000000000\",\"1.3333333333333333\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a quotient times a fraction, or times a quotient, is PostgreSQL's exact product, written without its trailing zeros (CHI-3178), and times NULL is NULL",
                sql: "SELECT 1 / 7.0 * 1.5 AS b, (1 / 3.0) * (1 / 3.0) AS c, (1 / 3.0) * NULL AS n",
                expected_csv: "\"b\",\"c\",\"n\"\n\"0.21428571428571428571\",\"0.1111111111111111111088888888888888888889\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "a moving avg over a window frame answers PostgreSQL's values, written without its trailing zeros (CHI-3178)",
                sql: "SELECT x, avg(x) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS m FROM (VALUES (1), (2), (4)) AS v(x) ORDER BY x",
                expected_csv: "\"x\",\"m\"\n\"1\",\"1\"\n\"2\",\"1.5\"\n\"4\",\"3\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "round and trunc read their places from a column per row, keeping the value's own places where PostgreSQL drops the rest (2.57, 2.56; CHI-3180), and NULL places give NULL",
                sql: "SELECT round(x, n) AS r, trunc(x, n) AS t, round(1.5, NULL) AS z FROM (VALUES (2.567, 2)) AS v(x, n)",
                expected_csv: "\"r\",\"t\",\"z\"\n\"2.570\",\"2.560\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "an integer beyond bigint, which DataFusion reads as unsigned, divides as a numeric",
                sql: "SELECT 12345678901234567890 / 3.0 AS u",
                expected_csv: "\"u\"\n\"4115226300411522630.0\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "numeric literals and unconstrained casts keep the places they are written with",
                sql: "SELECT 0.1 + 0.2 AS s, 1.50 * 2 AS m, CAST(1.5 AS numeric) AS n, CAST(2 AS numeric) AS i, round(-2.5) AS h, round(1234.5678, -2) AS c",
                expected_csv: "\"s\",\"m\",\"n\",\"i\",\"h\",\"c\"\n\"0.3\",\"3.00\",\"1.5\",\"2\",\"-3\",\"1200\"\n",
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
fn given_a_numeric_quotient_when_read_in_binary_then_each_row_is_postgres_binary_numeric_with_its_scale()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL's binary numeric: digit count, weight, sign, display scale, then base-10000 digits.
        let test_cases = [DevBinaryTestCase {
            description: "1.5000000000000000 at scale 16, 33333.333333333333 at scale 12 in the same column, and NULL as NULL",
            sql: "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (NULL, 1, 3)) AS v(n, d, o) ORDER BY o",
            expected_type: Type::NUMERIC,
            expected_values: &[
                Some(&[0, 2, 0, 0, 0, 0, 0, 16, 0, 1, 0x13, 0x88]),
                Some(&[
                    0, 5, 0, 1, 0, 0, 0, 12, 0, 3, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05,
                ]),
                None,
            ],
        }];
        for test_case in test_cases {
            let rows = client
                .query(test_case.sql, &[])
                .await
                .expect("the prepared query is answered");
            let types: Vec<Type> = rows
                .iter()
                .map(|row| row.columns()[0].type_().clone())
                .collect();
            let values: Vec<Option<Vec<u8>>> = rows
                .iter()
                .map(|row| row.get::<_, Option<WireBytes>>(0).map(|bytes| bytes.0))
                .collect();
            let expected_values: Vec<Option<Vec<u8>>> = test_case
                .expected_values
                .iter()
                .map(|value| value.map(<[u8]>::to_vec))
                .collect();
            assert_eq!(
                (types, values),
                (
                    vec![test_case.expected_type; expected_values.len()],
                    expected_values
                ),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_a_quotient_beyond_what_dev_holds_or_an_operation_scaled_by_one_when_sent_then_dev_refuses_it()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "PostgreSQL answers 1e-28 with 48 places, more than the 40 dev holds",
                statement: "SELECT 1 / 10000000000000000000000000000.0 AS deep",
                expected_code: "0A000",
                expected_message: "dev holds a numeric quotient or average to 40 decimal places; PostgreSQL's answer needs 48",
            },
            DevRefusalTestCase {
                description: "a quotient with 38 integer digits is more than the 36 dev holds",
                statement: "SELECT 1000000000000000000000000000000000000 / 0.1 AS big",
                expected_code: "22003",
                expected_message: "numeric value out of range: dev holds a quotient or average to 36 integer digits",
            },
            DevRefusalTestCase {
                description: "a division by zero is PostgreSQL's error",
                statement: "SELECT 1 / 0.0 AS z",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a division of a quotient, which PostgreSQL scales by the quotient's display scale",
                statement: "SELECT (7.0 / 2) / 3 AS nested",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's division of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "an avg of quotients",
                statement: "SELECT avg(x / 3) AS a FROM (VALUES (1.0), (2.0)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's avg of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "a quotient cast to text, which PostgreSQL writes at its display scale",
                statement: "SELECT CAST(7.0 / 2 AS text) AS t",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's cast to text of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "an avg joined to text",
                statement: "SELECT avg(x) || ' orders' AS t FROM (VALUES (1), (2)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's cast to text of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "quotients joined as text from an array",
                statement: "SELECT array_to_string(array_agg(x / 4.0), ',') AS t FROM (VALUES (1), (2)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's array_to_string of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "sqrt of a quotient, which PostgreSQL scales by the quotient's display scale",
                statement: "SELECT sqrt(7.0 / 2) AS f",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's sqrt of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "ln of a quotient",
                statement: "SELECT ln(7.0 / 2) AS f",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's ln of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "exp of a quotient",
                statement: "SELECT exp(7.0 / 2) AS f",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's exp of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "power of an avg",
                statement: "SELECT power(avg(x), 2) AS p FROM (VALUES (1), (2)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's power of one depends on; this statement is refused",
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .simple_query(test_case.statement)
                .await
                .expect_err(test_case.description);
            let refusal = error
                .as_db_error()
                .map(|error| (error.code().code(), error.message()));
            assert_eq!(
                refusal,
                Some((test_case.expected_code, test_case.expected_message)),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_dates_timestamps_and_intervals_when_queried_then_dev_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a date and an interval give a timestamp, whichever comes first",
                sql: "SELECT DATE '2024-01-31' + INTERVAL '1 month' AS plus_month, \
                      TIMESTAMP '2024-01-01 00:00:00' - INTERVAL '90 minutes' AS minus, \
                      INTERVAL '1 day' + DATE '2024-02-28' AS ahead",
                expected_csv: "\"plus_month\",\"minus\",\"ahead\"\n\"2024-02-29 00:00:00\",\"2023-12-31 22:30:00\",\"2024-02-29 00:00:00\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a timestamp less a timestamp carries whole days out of its hours",
                sql: "SELECT TIMESTAMP '2024-03-10 12:00:00' - TIMESTAMP '2024-03-09 06:30:00' AS diff, \
                      TIMESTAMP '2024-03-10 12:00:00' - TIMESTAMP '2024-03-10 06:30:00' AS hours",
                expected_csv: "\"diff\",\"hours\"\n\"1 day 05:30:00\",\"05:30:00\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "EXTRACT gives a numeric with PostgreSQL's places for each unit, none for an epoch of a date",
                sql: "SELECT EXTRACT(YEAR FROM TIMESTAMP '2024-05-17 10:00:00') AS y, EXTRACT(DOW FROM DATE '2024-05-19') AS dow, \
                      EXTRACT(EPOCH FROM TIMESTAMP '2024-01-01 00:00:00') AS epoch, EXTRACT(EPOCH FROM DATE '2024-01-01') AS depoch",
                expected_csv: "\"y\",\"dow\",\"epoch\",\"depoch\"\n\"2024\",\"0\",\"1704067200.000000\",\"1704067200\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "EXTRACT of seconds and milliseconds keeps their fraction",
                sql: "SELECT EXTRACT(SECOND FROM TIMESTAMP '2024-01-01 10:00:05.25') AS s, \
                      EXTRACT(MILLISECONDS FROM TIMESTAMP '2024-01-01 10:00:05.25') AS ms, \
                      EXTRACT(MICROSECONDS FROM TIMESTAMP '2024-01-01 10:00:05.25') AS us, \
                      EXTRACT(QUARTER FROM DATE '2024-05-19') AS q",
                expected_csv: "\"s\",\"ms\",\"us\",\"q\"\n\"5.250000\",\"5250.000\",\"5250000\",\"2\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a timestamptz is written with its offset, in UTC",
                sql: "SELECT TIMESTAMPTZ '2024-01-01 00:00:00+00' AS tz_utc, CAST('2024-06-01 12:00:00+02' AS timestamptz) AS cast_tz",
                expected_csv: "\"tz_utc\",\"cast_tz\"\n\"2024-01-01 00:00:00+00\",\"2024-06-01 10:00:00+00\"\n",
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
#[ignore = "needs Java and SQLMETRIC_PGJDBC_JAR; run with make test-drivers"]
fn given_metabases_driver_when_reading_numeric_quotients_in_binary_then_each_row_keeps_postgres_scale()
 {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [DevDriverCatalogTestCase {
        description: "pgjdbc reads each quotient's binary numeric as PostgreSQL's BigDecimal, and NULL as null",
        step: &[
            "binary",
            "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (5, 100000.0, 3), (NULL, 1, 4)) AS v(n, d, o) ORDER BY o",
        ],
        expected_csv: "\"q\"\n\"1.5000000000000000\"\n\"33333.333333333333\"\n\"0.000050000000000000000000\"\n\n",
    }];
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
#[ignore = "needs the .NET 10 SDK; run with make test-drivers"]
fn given_power_bis_driver_when_reading_numeric_quotients_then_each_row_keeps_postgres_scale() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [DevDriverCatalogTestCase {
        description: "Npgsql reads each quotient's binary numeric as a decimal with PostgreSQL's scale, and NULL as null",
        step: &[
            "query",
            "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (5, 100000.0, 3), (NULL, 1, 4)) AS v(n, d, o) ORDER BY o",
        ],
        expected_csv: "\"q\"\n\"1.5000000000000000\"\n\"33333.333333333333\"\n\"0.000050000000000000000000\"\n\n",
    }];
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
fn given_text_and_floats_cast_to_numeric_when_queried_then_dev_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "text cast to numeric keeps every digit and the places it is written with, around spaces and through an exponent (CHI-3180)",
                sql: "SELECT '1.234567890123'::numeric AS a, '1.50'::numeric AS b, ' 12 '::numeric AS c, '1e5'::numeric AS d, '1.5E-3'::numeric AS e",
                expected_csv: "\"a\",\"b\",\"c\",\"d\",\"e\"\n\"1.234567890123\",\"1.50\",\"12\",\"100000\",\"0.0015\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a double precision cast to numeric keeps its 15 significant digits and a real its 6 (CHI-3180)",
                sql: "SELECT 1e-12::float8::numeric AS f, (0.1::float8 + 0.2::float8)::numeric AS g, 1234567.123456789::float8::numeric AS h, 1e20::float8::numeric AS i, 1.5::float4::numeric AS j, 0.1::float4::numeric AS k",
                expected_csv: "\"f\",\"g\",\"h\",\"i\",\"j\",\"k\"\n\"0.000000000001\",\"0.3\",\"1234567.12345679\",\"100000000000000000000\",\"1.5\",\"0.1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a column of text cast to numeric gives each row its value",
                sql: "SELECT x::numeric AS n FROM (VALUES ('2.5', 1), (' -3 ', 2), ('1e2', 3), ('0.12345678901', 4)) AS v(x, o) ORDER BY o",
                expected_csv: "\"n\"\n\"2.5\"\n\"-3\"\n\"100\"\n\"0.12345678901\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a column of floats cast to numeric gives each row its 15 significant digits",
                sql: "SELECT x::numeric AS n FROM (VALUES (0.25::float8, 1), (1e-3::float8, 2), (1234567.123456789::float8, 3)) AS v(x, o) ORDER BY o",
                expected_csv: "\"n\"\n\"0.25\"\n\"0.001\"\n\"1234567.12345679\"\n",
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
fn given_a_numeric_cast_dev_cannot_hold_when_sent_then_dev_refuses_it() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "blank text is no number, as PostgreSQL says",
                statement: "SELECT ' '::numeric AS n",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type numeric: \" \"",
            },
            DevRefusalTestCase {
                description: "NaN, which dev's decimals do not hold",
                statement: "SELECT 'NaN'::numeric AS n",
                expected_code: "0A000",
                expected_message: "dev's numerics do not hold NaN",
            },
            DevRefusalTestCase {
                description: "an infinite float, which PostgreSQL casts to an infinite numeric",
                statement: "SELECT 'Infinity'::float8::numeric AS n",
                expected_code: "0A000",
                expected_message: "dev's numerics do not hold Infinity",
            },
            DevRefusalTestCase {
                description: "PostgreSQL reads 1e400 as a numeric of 401 digits, more than the 76 dev holds, rather than as a float (CHI-3180)",
                statement: "SELECT 1e400 AS big",
                expected_code: "0A000",
                expected_message: "dev holds a numeric to 76 digits; this value needs 401",
            },
            DevRefusalTestCase {
                description: "a row of a text column needing 41 places, more than the 40 dev gives the column",
                statement: "SELECT x::numeric AS n FROM (VALUES ('1e-41')) AS v(x)",
                expected_code: "0A000",
                expected_message: "dev casts a column of text or floats to numeric with 40 decimal places; PostgreSQL's value needs 41",
            },
        ];
        for test_case in test_cases {
            let error: tokio_postgres::Error = client
                .simple_query(test_case.statement)
                .await
                .expect_err(test_case.description);
            let refusal = error
                .as_db_error()
                .map(|error| (error.code().code(), error.message()));
            assert_eq!(
                refusal,
                Some((test_case.expected_code, test_case.expected_message)),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
fn given_an_error_postgres_raises_when_dev_meets_it_then_dev_refuses_with_postgres_sqlstate() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's SQLSTATEs and messages.
        let test_cases = [
            DevRefusalTestCase {
                description: "text that is written as no date",
                statement: "SELECT CAST('nope' AS date) AS bad",
                expected_code: "22007",
                expected_message: "invalid input syntax for type date: \"nope\"",
            },
            DevRefusalTestCase {
                description: "a date whose day is out of range",
                statement: "SELECT CAST('2024-02-30' AS date) AS bad",
                expected_code: "22008",
                expected_message: "date/time field value out of range: \"2024-02-30\"",
            },
            DevRefusalTestCase {
                description: "a fraction cast to a bigint",
                statement: "SELECT CAST('1.5' AS bigint) AS bad",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type bigint: \"1.5\"",
            },
            DevRefusalTestCase {
                description: "a remainder of a division by zero",
                statement: "SELECT 5 % 0 AS m",
                expected_code: "22012",
                expected_message: "division by zero",
            },
        ];
        for test_case in test_cases {
            let simple = client.simple_query(test_case.statement).await.err();
            let extended = client.query(test_case.statement, &[]).await.err();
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
        }
    });
}
