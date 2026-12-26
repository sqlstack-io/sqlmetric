//! `sqlmetric dev`'s arithmetic and dates as PostgreSQL 17 answers them: `numeric` division and `avg` at PostgreSQL's scale for each row, in text and binary, refused rather than rounded beyond what dev holds; dates and timestamps with intervals, `EXTRACT` and `timestamptz`.

use tokio_postgres::types::Type;

use crate::helpers::{
    block_on, dev_client, dev_csv, dev_server, native_shop_warehouse, npgsql_csv, on_the_fallback,
    pgjdbc_csv, psycopg_csv, shop_root,
};
use crate::test_types::{
    DevBinaryTestCase, DevBoundBinaryTestCase, DevCatalogAnswerTestCase, DevDriverCatalogTestCase,
    DevRefusalTestCase, WireBytes,
};

/// A product of quotients and text cast to numeric, whose rows PostgreSQL 17 writes at different scales in one column, and its answer.
const NESTED_SCALES_QUERY: &str = "SELECT (n / d) * 2 AS p, x::numeric AS t FROM (VALUES (7.0, 2, '1.50', 1), (100000, 3, '2.5', 2)) AS v(n, d, x, o) ORDER BY o";
const NESTED_SCALES_CSV: &str =
    "\"p\",\"t\"\n\"7.0000000000000000\",\"1.50\"\n\"66666.666666666666\",\"2.5\"\n";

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
                description: "an avg joined to text keeps its display scale",
                sql: "SELECT avg(x) || ' orders' AS t FROM (VALUES (1), (2)) AS v(x)",
                expected_csv: "\"t\"\n\"1.5000000000000000 orders\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "avg(DISTINCT) averages each value once",
                sql: "SELECT avg(DISTINCT x) AS d, avg(x) AS a FROM (VALUES (1), (1), (2)) AS v(x)",
                expected_csv: "\"d\",\"a\"\n\"1.5000000000000000\",\"1.3333333333333333\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a quotient times a fraction, or times a quotient, is PostgreSQL's exact product at the sum of their display scales, and times NULL is NULL",
                sql: "SELECT 1 / 7.0 * 1.5 AS b, (1 / 3.0) * (1 / 3.0) AS c, (1 / 3.0) * NULL AS n",
                expected_csv: "\"b\",\"c\",\"n\"\n\"0.214285714285714285710\",\"0.1111111111111111111088888888888888888889\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "a moving avg over a window frame answers PostgreSQL's values at each window's display scale",
                sql: "SELECT x, avg(x) OVER (ORDER BY x ROWS BETWEEN 1 PRECEDING AND CURRENT ROW) AS m FROM (VALUES (1), (2), (4)) AS v(x) ORDER BY x",
                expected_csv: "\"x\",\"m\"\n\"1\",\"1.00000000000000000000\"\n\"2\",\"1.5000000000000000\"\n\"4\",\"3.0000000000000000\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "DISTINCT and GROUP BY write the first of equal values they meet, as PostgreSQL 17 does",
                sql: "SELECT x::numeric AS g, count(*) AS c FROM (VALUES ('1.5'), ('1.50'), ('2')) AS v(x) GROUP BY 1 \
                      UNION ALL SELECT DISTINCT x::numeric, 0 FROM (VALUES ('3.5'), ('3.500')) AS w(x) ORDER BY 1",
                expected_csv: "\"g\",\"c\"\n\"1.5\",\"2\"\n\"2\",\"1\"\n\"3.5\",\"0\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "round and trunc read their places from a column per row, as PostgreSQL 17 writes them, and NULL places give NULL",
                sql: "SELECT round(x, n) AS r, trunc(x, n) AS t, round(1.5, NULL) AS z FROM (VALUES (2.567, 2)) AS v(x, n)",
                expected_csv: "\"r\",\"t\",\"z\"\n\"2.57\",\"2.56\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "a quotient of 48 places and NaN cast from text, over VALUES, which the engine answers as PostgreSQL 17 writes them; under a condition only the fallback runs, it refuses them",
                sql: "SELECT 1 / x AS deep, 'NaN'::numeric AS n FROM (VALUES (10000000000000000000000000000.0)) AS v(x)",
                expected_csv: "\"deep\",\"n\"\n\"0.000000000000000000000000000100000000000000000000\",\"NaN\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a quotient of 38 integer digits, an infinite float, 1e400 and 41 places, over VALUES, which the engine answers as PostgreSQL 17 writes them; under a condition only the fallback runs, it refuses them",
                sql: "SELECT x / 0.1 AS big, 'Infinity'::float8::numeric AS inf, '1e-41'::numeric AS tiny FROM (VALUES (1000000000000000000000000000000000000)) AS v(x)",
                expected_csv: "\"big\",\"inf\",\"tiny\"\n\"10000000000000000000000000000000000000.0\",\"Infinity\",\"0.00000000000000000000000000000000000000001\"\n",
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
        let test_cases = [
            DevBinaryTestCase {
                description: "1.5000000000000000 at scale 16, 33333.333333333333 at scale 12 in the same column, and NULL as NULL",
                sql: "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (NULL, 1, 3)) AS v(n, d, o) ORDER BY o",
                expected_type: Type::NUMERIC,
                expected_values: &[
                    Some(&[0, 2, 0, 0, 0, 0, 0, 16, 0, 1, 0x13, 0x88]),
                    Some(&[
                        0, 5, 0, 1, 0, 0, 0, 12, 0, 3, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05, 0x0d,
                        0x05,
                    ]),
                    None,
                ],
            },
            DevBinaryTestCase {
                description: "NaN, which has no digits, by its sign word alone",
                sql: "SELECT 'NaN'::numeric AS n",
                expected_type: Type::NUMERIC,
                expected_values: &[Some(&[0, 0, 0, 0, 0xc0, 0, 0, 0])],
            },
            DevBinaryTestCase {
                description: "Infinity, which has no digits, by its sign word alone",
                sql: "SELECT 'Infinity'::numeric AS n",
                expected_type: Type::NUMERIC,
                expected_values: &[Some(&[0, 0, 0, 0, 0xd0, 0, 0, 0])],
            },
            DevBinaryTestCase {
                description: "-Infinity, which has no digits, by its sign word alone",
                sql: "SELECT '-Infinity'::numeric AS n",
                expected_type: Type::NUMERIC,
                expected_values: &[Some(&[0, 0, 0, 0, 0xf0, 0, 0, 0])],
            },
            DevBinaryTestCase {
                description: "a quotient of a quotient, prepared and bound, at PostgreSQL's scale 20 rather than refused",
                sql: "SELECT (1 / 3.0) / 2 AS h",
                expected_type: Type::NUMERIC,
                expected_values: &[Some(&[
                    0, 5, 0xff, 0xff, 0, 0, 0, 20, 0x06, 0x82, 0x1a, 0x0a, 0x1a, 0x0a, 0x1a, 0x0a,
                    0x1a, 0x0b,
                ])],
            },
        ];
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
                description: "PostgreSQL answers 1e-28 with 48 places, more than the 40 dev holds for a column",
                statement: concat!(
                    "SELECT 1 / x AS deep FROM (VALUES (10000000000000000000000000000.0)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "dev holds a numeric quotient or average to 40 decimal places; PostgreSQL's answer needs 48",
            },
            DevRefusalTestCase {
                description: "a quotient with 38 integer digits is more than the 36 dev holds",
                statement: concat!(
                    "SELECT x / 0.1 AS big FROM (VALUES (1000000000000000000000000000000000000)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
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
                description: "quotients joined as text from an array, in a query DataFusion answers, here for its regular expression",
                statement: concat!(
                    "SELECT array_to_string(array_agg(x / 4.0), ',') AS t FROM (VALUES (1), (2)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's array_to_string of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "an avg joined to text in a query DataFusion answers, here for its regular expression",
                statement: concat!(
                    "SELECT avg(x) || ' orders' AS t FROM (VALUES (1), (2)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not carry the display scale of a numeric division, avg or cast result, which PostgreSQL's cast to text of one depends on; this statement is refused",
            },
            DevRefusalTestCase {
                description: "sqrt of a quotient, which PostgreSQL computes over numeric",
                statement: "SELECT sqrt(x / 2) AS f FROM (VALUES (7.0)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not compute sqrt() over numeric values digit for digit as PostgreSQL 17 does, so this statement is refused; cast to double precision for PostgreSQL's float answer, as sqrt(x::float8)",
            },
            DevRefusalTestCase {
                description: "ln of a quotient",
                statement: "SELECT ln(x / 2) AS f FROM (VALUES (7.0)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not compute ln() over numeric values digit for digit as PostgreSQL 17 does, so this statement is refused; cast to double precision for PostgreSQL's float answer, as ln(x::float8)",
            },
            DevRefusalTestCase {
                description: "exp of a quotient",
                statement: "SELECT exp(x / 2) AS f FROM (VALUES (7.0)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not compute exp() over numeric values digit for digit as PostgreSQL 17 does, so this statement is refused; cast to double precision for PostgreSQL's float answer, as exp(x::float8)",
            },
            DevRefusalTestCase {
                description: "power of an avg",
                statement: "SELECT power(avg(x), 2) AS p FROM (VALUES (1), (2)) AS v(x)",
                expected_code: "0A000",
                expected_message: "sqlmetric dev does not compute power() over numeric values digit for digit as PostgreSQL 17 does, so this statement is refused; cast to double precision for PostgreSQL's float answer, as power(x::float8, y)",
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
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "pgjdbc reads each quotient's binary numeric as PostgreSQL's BigDecimal, and NULL as null",
            step: &[
                "binary",
                "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (5, 100000.0, 3), (NULL, 1, 4)) AS v(n, d, o) ORDER BY o",
            ],
            expected_csv: "\"q\"\n\"1.5000000000000000\"\n\"33333.333333333333\"\n\"0.000050000000000000000000\"\n\n",
        },
        DevDriverCatalogTestCase {
            description: "pgjdbc reads a product of quotients and text cast to numeric with PostgreSQL 17's scale in each row",
            step: &["binary", NESTED_SCALES_QUERY],
            expected_csv: NESTED_SCALES_CSV,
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
#[ignore = "needs the .NET 10 SDK; run with make test-drivers"]
fn given_power_bis_driver_when_reading_numeric_quotients_then_each_row_keeps_postgres_scale() {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "Npgsql reads each quotient's binary numeric as a decimal with PostgreSQL's scale, and NULL as null",
            step: &[
                "query",
                "SELECT n / d AS q FROM (VALUES (3.0, 2, 1), (100000.0, 3, 2), (5, 100000.0, 3), (NULL, 1, 4)) AS v(n, d, o) ORDER BY o",
            ],
            expected_csv: "\"q\"\n\"1.5000000000000000\"\n\"33333.333333333333\"\n\"0.000050000000000000000000\"\n\n",
        },
        DevDriverCatalogTestCase {
            description: "Npgsql reads a product of quotients and text cast to numeric with PostgreSQL 17's scale in each row",
            step: &["query", NESTED_SCALES_QUERY],
            expected_csv: NESTED_SCALES_CSV,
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
                description: "text cast to numeric may separate digits with underscores and write an integer in hexadecimal, octal or binary",
                sql: "SELECT '1_000.5_5'::numeric AS a, '-0x1A'::numeric AS b, '0x_1a'::numeric AS c, '0o17'::numeric AS d, '0b101'::numeric AS e, '1e1_0'::numeric AS f",
                expected_csv: "\"a\",\"b\",\"c\",\"d\",\"e\",\"f\"\n\"1000.55\",\"-26\",\"26\",\"15\",\"5\",\"10000000000\"\n",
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
fn given_the_largest_double_when_dev_rounds_it_below_its_shortest_form_then_dev_writes_postgres_17s_digits()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers; the regular expression keeps the second query on the fallback.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "the engine's largest doubles, rounded up past the largest double's digits, stay numbers",
                sql: "SET extra_float_digits = 0; SELECT '1.7976931348623157e308'::float8 AS m, '-1.7976931348623157e308'::float8 AS n",
                expected_csv: "\"m\",\"n\"\n\"1.79769313486232e+308\",\"-1.79769313486232e+308\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "the fallback's largest double is rounded the same",
                sql: concat!(
                    "SET extra_float_digits = -3; SELECT '1.7976931348623157e308'::float8 AS m WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"m\"\n\"1.79769313486e+308\"\n",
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
fn given_floats_dev_leaves_to_its_fallback_when_queried_then_dev_writes_them_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers; the regular expression keeps each query on the fallback.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a float is rounded once, from its exact value, below the shortest form, a real from its own value",
                sql: concat!(
                    "SET extra_float_digits = 0; SELECT '1019505.25'::float4 AS r, '7503178002050.233'::float8 AS d, '27790.05'::float4 AS s WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"r\",\"d\",\"s\"\n\"1.01951e+06\",\"7503178002050.23\",\"27790.1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a float rounded to fewer digits is rounded from its exact value too",
                sql: concat!(
                    "SET extra_float_digits = -4; SELECT '7503178002050.233'::float8 AS d WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"d\"\n\"7.5031780021e+12\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a float whose shorter digits lie exactly halfway to a neighbour takes more digits, as Ryu does",
                sql: concat!(
                    "SET extra_float_digits = 1; SELECT '20000000000000008'::float8 AS d, '16777218'::float4 AS r WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"d\",\"r\"\n\"2.0000000000000008e+16\",\"1.6777218e+07\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "the floats inside an array or a row are rounded once too, beside a float column",
                sql: concat!(
                    "SET extra_float_digits = 0; SELECT array[0.1::float8 + 0.2, 1 / 3::float8] AS a, row(0.1::float8 + 0.2) AS r, 0.1::float8 + 0.2 AS s WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"a\",\"r\",\"s\"\n\"{0.3,0.333333333333333}\",\"(0.3)\",\"0.3\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a cursor's floats inside an array are rounded for the client too",
                sql: concat!(
                    "BEGIN; SET extra_float_digits = 0; DECLARE floats CURSOR FOR SELECT array[1 / 3::float8] AS a WHERE ",
                    on_the_fallback!(),
                    "; FETCH ALL FROM floats; COMMIT"
                ),
                expected_csv: "\"a\"\n\"{0.333333333333333}\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a cursor over a query the engine answers rounds the floats inside its arrays for the client, as its float columns",
                sql: "BEGIN; SET extra_float_digits = 0; DECLARE engine_floats CURSOR FOR SELECT array[1 / 3::float8, NULL, '-0'::float8] AS a, \
                      array[1 / 3::float4] AS r, '[2:3]={1.5,0.1}'::float8[] AS d, 1 / 3::float8 AS s; FETCH ALL FROM engine_floats; COMMIT",
                expected_csv: "\"a\",\"r\",\"d\",\"s\"\n\"{0.333333333333333,NULL,-0}\",\"{0.333333333333333}\",\"[2:3]={1.5,0.1}\",\"0.333333333333333\"\n",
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
fn given_a_float_meeting_an_integer_on_the_fallback_when_queried_then_dev_answers_as_postgres_17() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's answers; the regular expression keeps each query on the fallback.
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "a real meeting an integer or a numeric is read as a double precision, as PostgreSQL 17's float48 and float84 operators read it",
                sql: concat!(
                    "SELECT 1 / 3::float4 AS q, 16777217 = 16777216::float4 AS e, 0.1::float4 * 3 AS m WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"q\",\"e\",\"m\"\n\"0.3333333333333333\",\"f\",\"0.30000000447034836\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "IN compares two or more constant items in their common type and a lone item or a column with = apart, as PostgreSQL 17 splits it",
                sql: concat!(
                    "SELECT 16777216::float4 IN (100::int8, 16777217) AS many, 16777216::float4 IN (16777217) AS one, v.e IN (v.r, NULL, 1.5::float4) AS mixed FROM (VALUES (16777217::float4, 16777217)) AS v(r, e) WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"many\",\"one\",\"mixed\"\n\"t\",\"f\",\n",
            },
            DevCatalogAnswerTestCase {
                description: "BETWEEN a float and integer or numeric bounds compares each bound apart",
                sql: concat!(
                    "SELECT 7::float8 NOT BETWEEN 9007199254740993::int8 AND 0.1 AS b, 16777217::float4 BETWEEN 16777217 AND 16777218 AS c WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"b\",\"c\"\n\"t\",\"f\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a column a subquery widened reads as a double precision in the query around it",
                sql: concat!(
                    "SELECT q IN (16777216, 16777217) AS sub FROM (SELECT 16777216::float4 + 1 AS q) s WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"sub\"\n\"t\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a VALUES column holding widened rows is a double precision",
                sql: concat!(
                    "SELECT v.a, v.a IN (16777216, 16777217) AS hit FROM (VALUES (1 / 3::float4), (16777216::float4 + 1)) AS v(a) WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"a\",\"hit\"\n\"0.3333333333333333\",\"f\"\n\"16777217\",\"t\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "an integer BETWEEN real bounds is compared as a double precision",
                sql: concat!(
                    "SELECT 16777217 BETWEEN 16777216::float4 AND 16777216::float4 AS b WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"b\"\n\"f\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a UNION ALL branch widened to a double precision widens the union's column",
                sql: concat!(
                    "SELECT q IN (16777216, 16777217) AS hit FROM (SELECT 16777216::float4 + 1 AS q UNION ALL SELECT 1::float4) s WHERE ",
                    on_the_fallback!(),
                    " ORDER BY 1"
                ),
                expected_csv: "\"hit\"\n\"f\"\n\"t\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a recursive CTE over a real mixed with an integer still answers",
                sql: concat!(
                    "WITH RECURSIVE r(x) AS (SELECT 1::float4 / 3 UNION ALL SELECT x * 2 FROM r WHERE x < 1) SELECT count(*) AS n FROM r WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"n\"\n\"3\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a real meeting an integer subquery column in IN or NOT IN is compared as a double precision",
                sql: concat!(
                    "SELECT 'i' AS k, count(*) AS n FROM (VALUES (16777216::float4, 16777217)) v(r, i) WHERE v.i IN (SELECT 16777216::float4) AND ",
                    on_the_fallback!(),
                    " \
                      UNION ALL SELECT 'n', count(*) FROM (VALUES (16777216::float4, 16777217)) v(r, i) WHERE v.r NOT IN (SELECT 16777217) AND ",
                    on_the_fallback!(),
                    " \
                      UNION ALL SELECT 'r', count(*) FROM (VALUES (16777216::float4, 16777217)) v(r, i) WHERE v.r IN (SELECT 16777217) AND ",
                    on_the_fallback!(),
                    " ORDER BY 1"
                ),
                expected_csv: "\"k\",\"n\"\n\"i\",\"0\"\n\"n\",\"1\"\n\"r\",\"0\"\n",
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
fn given_a_cast_to_a_bounded_character_type_when_queried_then_dev_keeps_postgres_17s_characters() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "each spelling of varchar(n) and char(n) keeps n characters, a char(n) column padded to n, and char alone keeps one",
                sql: concat!(
                    "SELECT 'abc'::varchar(2) AS a, CAST('abcd' AS character varying(3)) AS b, 'abc'::char(2) AS c, 'a'::char(3) AS d, 'xyz'::bpchar(2) AS e, 'xyz'::char AS f WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"a\",\"b\",\"c\",\"d\",\"e\",\"f\"\n\"ab\",\"abc\",\"ab\",\"a  \",\"xy\",\"x\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a char(n) inside an expression ignores its trailing spaces, as PostgreSQL 17 reads it as text and compares it",
                sql: concat!(
                    "SELECT length('a'::char(3)) AS l, 'a'::char(3) || '|' AS j, 'a '::char(3) = 'a' AS e, 12345::varchar(3) AS n WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"l\",\"j\",\"e\",\"n\"\n\"1\",\"a|\",\"t\",\"123\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "an unnamed column holding a bounded character cast is named as PostgreSQL 17 names it",
                sql: concat!(
                    "SELECT v::varchar(2), upper(v::char(1)) FROM (VALUES ('xyz')) t(v) WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"v\",\"upper\"\n\"xy\",\"X\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a cast to a length the value fits keeps it whole",
                sql: concat!(
                    "SELECT CAST(v AS VARCHAR(255)) AS s FROM (VALUES ('short')) t(v) WHERE ",
                    on_the_fallback!()
                ),
                expected_csv: "\"s\"\n\"short\"\n",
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
fn given_a_character_value_when_dev_answers_it_then_dev_keeps_postgres_17s_padding() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevCatalogAnswerTestCase {
                description: "an untyped literal compared with a char(n) is read as one, while LIKE, octet_length and concat keep its padding",
                sql: "SELECT 'a'::char(3) = 'a  ' AS e, 'a'::char(3) LIKE 'a' AS l, octet_length('a'::char(3)) AS o, concat('a'::char(3), '|') AS c",
                expected_csv: "\"e\",\"l\",\"o\",\"c\"\n\"t\",\"f\",\"3\",\"a  |\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a char(n) selected through a subquery keeps its padding",
                sql: "SELECT c FROM (SELECT 'a'::char(3) AS c) AS s",
                expected_csv: "\"c\"\n\"a  \"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a char(n) selected through a CTE keeps its padding, and reads as text without it",
                sql: "WITH w AS (SELECT 'ab'::char(4) AS c) SELECT c, c || '|' AS j FROM w",
                expected_csv: "\"c\",\"j\"\n\"ab  \",\"ab|\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "max of a char(n) answers the padded value",
                sql: "SELECT max(v::char(3)) AS m FROM (VALUES ('a'), ('b')) AS t(v)",
                expected_csv: "\"m\"\n\"b  \"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a char(n) orders without its trailing spaces, so a tab after them sorts after nothing",
                sql: "SELECT replace(v::char(3), E'\\t', 'T') AS c FROM (VALUES ('a'), (E'a\\t')) AS t(v) ORDER BY v::char(3)",
                expected_csv: "\"c\"\n\"a\"\n\"aT\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "char(n) values equal but for trailing spaces fall in one group",
                sql: "SELECT v::char(2) AS c, count(*) AS n FROM (VALUES ('a'), ('a '), ('b')) AS t(v) GROUP BY 1 ORDER BY 1",
                expected_csv: "\"c\",\"n\"\n\"a \",\"2\"\n\"b \",\"1\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "bare bpchar keeps its trailing spaces, and nullif and least answer the padded value they chose",
                sql: "SELECT 'xyz '::bpchar AS b, nullif('a'::char(3), 'b') AS n, least('b'::char(3), 'b '::bpchar) AS l",
                expected_csv: "\"b\",\"n\",\"l\"\n\"xyz \",\"a  \",\"b  \"\n",
            },
            DevCatalogAnswerTestCase {
                description: "nullif over a char(n) cast to another type answers that type's value, without the padding",
                sql: "SELECT nullif('a'::char(3)::text, 'b') || '|' AS t, nullif('1'::char(3)::int, 2) AS i, nullif('a'::char(3), 'a  '::text) || '|' AS x",
                expected_csv: "\"t\",\"i\",\"x\"\n\"a|\",\"1\",\"a|\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "the same catalog function call in DISTINCT and ORDER BY is one expression",
                sql: "SELECT DISTINCT quote_ident(v) AS q FROM (VALUES ('a'), ('a')) AS s(v) ORDER BY quote_ident(v)",
                expected_csv: "\"q\"\n\"a\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "a char(n) cast to \"char\" or bpchar keeps its spaces, so an all-space value stays a space",
                sql: "SELECT '   '::char(3)::\"char\" = ' '::\"char\" AS s, concat('a'::char(3)::bpchar, '|') AS b",
                expected_csv: "\"s\",\"b\"\n\"t\",\"a  |\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "pg_typeof's argument raises its error only where PostgreSQL computes it, not in a branch folding drops",
                sql: "SELECT CASE WHEN false THEN pg_typeof(1/0) END AS t, coalesce('x', pg_typeof(1/0)::text) AS c",
                expected_csv: "\"t\",\"c\"\n,\"x\"\n",
            },
            DevCatalogAnswerTestCase {
                description: "pg_typeof names its argument's type as format_type does",
                sql: "SELECT pg_typeof('a'::char(3))::text AS t, pg_typeof(1::int2)::text AS s, pg_typeof('a'::varchar(2))::text AS v",
                expected_csv: "\"t\",\"s\",\"v\"\n\"character\",\"smallint\",\"character varying\"\n",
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
fn given_a_character_value_where_postgres_keeps_its_padding_when_dev_falls_back_then_dev_refuses_it()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        let test_cases = [
            DevRefusalTestCase {
                description: "a comparison with an untyped literal ending in a space, which PostgreSQL reads as a char(n) and finds equal",
                statement: concat!(
                    "SELECT 'a'::char(3) = 'a  ' AS e WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "LIKE, which matches a char(n) with its padding",
                statement: concat!(
                    "SELECT 'a'::char(3) LIKE 'a' AS l WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "octet_length, which counts a char(n)'s padding",
                statement: concat!(
                    "SELECT octet_length('a'::char(3)) AS n WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "concat, which writes a char(n) with its padding",
                statement: concat!(
                    "SELECT concat('a'::char(3), '|') AS j WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "a char(n) selected through a subquery, which PostgreSQL answers padded",
                statement: concat!(
                    "SELECT c FROM (SELECT 'a'::char(3) AS c) AS s WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "max of a char(n), which PostgreSQL answers padded",
                statement: concat!(
                    "SELECT max(v::char(3)) AS m FROM (VALUES ('a')) AS t(v) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses v::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "an outermost char(n) column the query orders by, which PostgreSQL orders without its padding",
                statement: concat!(
                    "SELECT v::char(3) AS c FROM (VALUES ('a'), ('b')) AS t(v) WHERE ",
                    on_the_fallback!(),
                    " ORDER BY 1"
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses v::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "a comparison with a varchar, which PostgreSQL makes as one of char(n) values, ignoring the varchar's trailing spaces too",
                statement: concat!(
                    "SELECT 'a  '::varchar = 'a'::char(3) AS e WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "a cast to bpchar alone, which keeps a char(n)'s padding",
                statement: concat!(
                    "SELECT 'a'::char(3)::bpchar AS b WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses 'a'::CHAR(3); this statement is refused",
            },
            DevRefusalTestCase {
                description: "bpchar(0), whose length PostgreSQL refuses",
                statement: concat!("SELECT 'a'::bpchar(0) AS c WHERE ", on_the_fallback!()),
                expected_code: "22023",
                expected_message: "length for type char must be at least 1",
            },
            DevRefusalTestCase {
                description: "char(0), whose length PostgreSQL refuses",
                statement: concat!("SELECT 'a'::char(0) AS c WHERE ", on_the_fallback!()),
                expected_code: "22023",
                expected_message: "length for type char must be at least 1",
            },
            DevRefusalTestCase {
                description: "varchar(0), whose length PostgreSQL refuses",
                statement: concat!("SELECT 'a'::varchar(0) AS c WHERE ", on_the_fallback!()),
                expected_code: "22023",
                expected_message: "length for type varchar must be at least 1",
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
                description: "NaN in a column, which dev's decimals do not hold",
                statement: concat!(
                    "SELECT x::numeric AS n FROM (VALUES ('NaN')) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "dev's numerics do not hold NaN",
            },
            DevRefusalTestCase {
                description: "an infinite float, which PostgreSQL casts to an infinite numeric",
                statement: concat!(
                    "SELECT x::numeric AS n FROM (VALUES ('Infinity'::float8)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "dev's numerics do not hold Infinity",
            },
            DevRefusalTestCase {
                description: "PostgreSQL reads 1e400 as a numeric of 401 digits, more than the 76 dev holds, rather than as a float (CHI-3180)",
                statement: concat!(
                    "SELECT x AS big FROM (VALUES (1e400)) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
                expected_code: "0A000",
                expected_message: "dev holds a numeric to 76 digits; this value needs 401",
            },
            DevRefusalTestCase {
                description: "an underscore not between two digits",
                statement: "SELECT '1__0'::numeric AS n",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type numeric: \"1__0\"",
            },
            DevRefusalTestCase {
                description: "a hexadecimal integer with a fraction",
                statement: "SELECT '0x1A.5'::numeric AS n",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type numeric: \"0x1A.5\"",
            },
            DevRefusalTestCase {
                description: "a row of a text column needing 41 places, more than the 40 dev gives the column",
                statement: concat!(
                    "SELECT x::numeric AS n FROM (VALUES ('1e-41')) AS v(x) WHERE ",
                    on_the_fallback!()
                ),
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

#[test]
fn given_text_beyond_a_numbers_type_when_cast_then_dev_refuses_it_as_postgres_17_does() {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's SQLSTATEs and messages, where DataFusion answers Infinity or 0.
        let test_cases = [
            DevRefusalTestCase {
                description: "text beyond an integer's range",
                statement: "SELECT '99999999999'::int AS n",
                expected_code: "22003",
                expected_message: "value \"99999999999\" is out of range for type integer",
            },
            DevRefusalTestCase {
                description: "text with two signs, which is no integer rather than one out of range",
                statement: "SELECT '+-5'::int AS n",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type integer: \"+-5\"",
            },
            DevRefusalTestCase {
                description: "text beyond a smallint's range",
                statement: "SELECT x::smallint AS n FROM (VALUES ('40000')) AS v(x)",
                expected_code: "22003",
                expected_message: "value \"40000\" is out of range for type smallint",
            },
            DevRefusalTestCase {
                description: "text beyond a double precision's range",
                statement: "SELECT '1e400'::float8 AS f",
                expected_code: "22003",
                expected_message: "\"1e400\" is out of range for type double precision",
            },
            DevRefusalTestCase {
                description: "text too small for a double precision, which DataFusion reads as 0",
                statement: "SELECT x::float8 AS f FROM (VALUES ('1e-400')) AS v(x)",
                expected_code: "22003",
                expected_message: "\"1e-400\" is out of range for type double precision",
            },
            DevRefusalTestCase {
                description: "text beyond a real's range",
                statement: "SELECT '1e40'::real AS f",
                expected_code: "22003",
                expected_message: "\"1e40\" is out of range for type real",
            },
            DevRefusalTestCase {
                description: "text that is no float",
                statement: "SELECT 'abc'::float8 AS f",
                expected_code: "22P02",
                expected_message: "invalid input syntax for type double precision: \"abc\"",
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
fn given_a_division_or_remainder_by_zero_of_any_number_when_sent_then_dev_refuses_it_as_postgres_17_does()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL 17's SQLSTATEs and messages; DataFusion answers a float divided by zero as Infinity or NaN.
        let test_cases = [
            DevRefusalTestCase {
                description: "a double precision divided by zero",
                statement: "SELECT 1::float8 / 0 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a real divided by a real zero",
                statement: "SELECT 1::float4 / 0::float4 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "zero divided by zero, which DataFusion answers NaN",
                statement: "SELECT 0::float8 / 0 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "Infinity divided by zero",
                statement: "SELECT 'Infinity'::float8 / 0 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a column of floats divided by a column holding zero",
                statement: "SELECT x / y AS q FROM (VALUES (1.0::float8, 0.0::float8)) AS v(x, y)",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a smallint divided by zero",
                statement: "SELECT 1::int2 / 0::int2 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a bigint divided by zero",
                statement: "SELECT 1::int8 / 0::int8 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a numeric divided by zero",
                statement: "SELECT 1.5 / 0 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a smallint's remainder by zero",
                statement: "SELECT 1::int2 % 0::int2 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "an integer column's remainder by a column holding zero",
                statement: "SELECT x % y AS q FROM (VALUES (1, 0)) AS v(x, y)",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a numeric's remainder by zero",
                statement: "SELECT 1.5 % 0 AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "mod of a bigint by zero",
                statement: "SELECT mod(1::int8, 0::int8) AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "mod of a numeric by zero",
                statement: "SELECT mod(1.5, 0) AS q",
                expected_code: "22012",
                expected_message: "division by zero",
            },
            DevRefusalTestCase {
                description: "a double precision's remainder, which PostgreSQL has no operator for, where DataFusion answers NaN by zero",
                statement: "SELECT 1::float8 % 0::float8 AS q",
                expected_code: "42883",
                expected_message: "operator does not exist: double precision % double precision",
            },
            DevRefusalTestCase {
                description: "a real's remainder",
                statement: "SELECT 1::float4 % 2::float4 AS q",
                expected_code: "42883",
                expected_message: "operator does not exist: real % real",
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
        assert_eq!(
            dev_csv(
                &client,
                "SELECT mod(7, 3) AS a, mod(-7, 3) AS b, mod(-7.5, 2) AS c, 1::float8 / 4 AS d, 'NaN'::float8 / 0 AS e"
            )
            .await,
            "\"a\",\"b\",\"c\",\"d\",\"e\"\n\"1\",\"-1\",\"-1.5\",\"0.25\",\"NaN\"\n",
            "mod answers as PostgreSQL 17's, a float divided by a non-zero divisor still answers, and NaN divided by zero is NaN"
        );
    });
}

#[test]
fn given_text_bound_to_a_parameter_cast_to_numeric_when_divided_then_dev_answers_at_the_bound_texts_scale()
 {
    block_on(async {
        let warehouse = native_shop_warehouse();
        let server = dev_server((&shop_root(), warehouse.path()), &[]);
        let client = dev_client(&server).await;
        // PostgreSQL scales the quotient by the places of the text bound once the statement runs, not when it is described.
        let test_cases = [
            DevBoundBinaryTestCase {
                description: "2.50 / 3 at scale 20",
                bound: "2.50",
                expected_value: &[
                    0, 5, 0xff, 0xff, 0, 0, 0, 20, 0x20, 0x8d, 0x0d, 0x05, 0x0d, 0x05, 0x0d, 0x05,
                    0x0d, 0x05,
                ],
            },
            DevBoundBinaryTestCase {
                description: "300000 / 3 at scale 12",
                bound: "300000",
                expected_value: &[0, 1, 0, 1, 0, 0, 0, 12, 0, 10],
            },
        ];
        for test_case in test_cases {
            let row = client
                .query_typed_one(
                    "SELECT $1::numeric / 3 AS q",
                    &[(&test_case.bound, Type::TEXT)],
                )
                .await
                .expect(test_case.description);
            assert_eq!(
                row.get::<_, Option<WireBytes>>(0).map(|bytes| bytes.0),
                Some(test_case.expected_value.to_vec()),
                "{}",
                test_case.description
            );
        }
    });
}

#[test]
#[ignore = "needs SQLMETRIC_PYTHON with psycopg and SQLAlchemy; run with make test-drivers"]
fn given_supersets_driver_when_binding_parameters_to_numeric_and_float_casts_then_dev_answers_or_refuses_as_postgres_17()
 {
    let warehouse = native_shop_warehouse();
    let server = dev_server((&shop_root(), warehouse.path()), &[]);
    // PostgreSQL 17's answers and refusals, through psycopg over the extended protocol.
    let test_cases = [
        DevDriverCatalogTestCase {
            description: "a Decimal parameter cast to numeric divides at PostgreSQL's scale",
            step: &["decimal", "SELECT %s::numeric / 3 AS q", "2.50"],
            expected_csv: "\"q\"\n\"0.83333333333333333333\"\n",
        },
        DevDriverCatalogTestCase {
            description: "an integer parameter cast to numeric divides at PostgreSQL's scale",
            step: &["integer", "SELECT %s::numeric / 3 AS q", "7"],
            expected_csv: "\"q\"\n\"2.3333333333333333\"\n",
        },
        DevDriverCatalogTestCase {
            description: "an untyped text parameter cast to numeric divides at the scale of the text bound, as PostgreSQL scales it",
            step: &["prepared", "SELECT %s::numeric / 3 AS q", "300000"],
            expected_csv: "\"q\"\n\"100000.000000000000\"\n",
        },
        DevDriverCatalogTestCase {
            description: "a text parameter beyond a double precision's range, which arrow-pg binds as Infinity",
            step: &["refused", "SELECT %s::float8 AS f", "1e400"],
            expected_csv: "\"code\",\"message\"\n\"22003\",\"\"\"1e400\"\" is out of range for type double precision\"\n",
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
