//! Which filters a query may send.

use sqlmetric::expressions::main::check_query_filter::check_query_filter;

use crate::test_types::QueryFilterTestCase;

/// The start of every allowlist refusal.
const NOT_ALLOWED: &str = "a query's filter takes columns, literals, operators, CASE, casts and the listed scalar functions; ";

/// The refusal of a subquery, which the row-reader check gives before the allowlist runs.
const BEYOND_ROW: &str =
    "an expression reads only its own row's columns, and a subquery node reads beyond them";

#[test]
fn given_a_query_filter_when_checked_then_only_allowed_expressions_pass() {
    let test_cases = [
        QueryFilterTestCase {
            description: "comparisons, ranges, lists, patterns and null tests over dotted names",
            sql: "orders.status <> 'cancelled' AND orders.channel IN ('web', 'store') AND NOT (amount <= -1.5 OR amount IS NULL) AND name NOT ILIKE 'test%' ESCAPE '\\' AND a IS NOT DISTINCT FROM b AND flag IS NOT TRUE",
            expected_refusal: None,
        },
        QueryFilterTestCase {
            description: "time filters a BI tool or MetricFlow sends, with an uppercase function name",
            sql: "metric_time__month BETWEEN TIMESTAMP '2024-06-01' AND TIMESTAMP '2025-03-01' AND DATE_TRUNC('month', ordered_at) >= DATE '2024-01-01' - INTERVAL 1 MONTH AND EXTRACT(isodow FROM metric_time__day) = 1 AND CAST(ordered_at AS DATE) < '2025-01-01'::DATE",
            expected_refusal: None,
        },
        QueryFilterTestCase {
            description: "CASE, COALESCE and pure text and number functions",
            sql: "CASE WHEN coalesce(region, '') = '' THEN 'none' ELSE upper(trim(region)) END || '-' = 'EU-' AND round(nullif(discount, 0), 2) > 0.1",
            expected_refusal: None,
        },
        QueryFilterTestCase {
            description: "the server's version",
            sql: "version() LIKE 'v1%'",
            expected_refusal: Some(format!(
                "{NOT_ALLOWED}the function version() is not allowed"
            )),
        },
        QueryFilterTestCase {
            description: "the session's database",
            sql: "current_database() = 'shop'",
            expected_refusal: Some(format!(
                "{NOT_ALLOWED}the function current_database() is not allowed"
            )),
        },
        QueryFilterTestCase {
            description: "the clock, which answers differently on every run",
            sql: "ordered_at > now() - INTERVAL 30 DAY",
            expected_refusal: Some(format!("{NOT_ALLOWED}the function now() is not allowed")),
        },
        QueryFilterTestCase {
            description: "a refused function inside an allowed one",
            sql: "round(random(), 2) > 0.5",
            expected_refusal: Some(format!("{NOT_ALLOWED}a random node is not allowed")),
        },
        QueryFilterTestCase {
            description: "a file reader",
            sql: "read_csv('/etc/passwd') IS NOT NULL",
            expected_refusal: Some(format!(
                "{NOT_ALLOWED}the function read_csv() is not allowed"
            )),
        },
        QueryFilterTestCase {
            description: "a regular expression",
            sql: "name ~ '(a+)+$'",
            expected_refusal: Some(format!("{NOT_ALLOWED}a regexp_like node is not allowed")),
        },
        QueryFilterTestCase {
            description: "an aggregate",
            sql: "sum(amount) > 0",
            expected_refusal: Some(format!("{NOT_ALLOWED}a sum node is not allowed")),
        },
        QueryFilterTestCase {
            description: "a window function",
            sql: "row_number() OVER () = 1",
            expected_refusal: Some(format!(
                "{NOT_ALLOWED}a window_function node is not allowed"
            )),
        },
        QueryFilterTestCase {
            description: "a parameter",
            sql: "region = $1",
            expected_refusal: Some(format!("{NOT_ALLOWED}a parameter node is not allowed")),
        },
        QueryFilterTestCase {
            description: "a trailing comment is allowed",
            sql: "orders.channel = 'web' -- online only",
            expected_refusal: None,
        },
        QueryFilterTestCase {
            description: "a typed-call marker would hide its second argument from the check",
            sql: "__polyglot_typed_like(orders.channel, version()) = 'web'",
            expected_refusal: Some(format!(
                "{NOT_ALLOWED}a typed expression marker is not allowed"
            )),
        },
        QueryFilterTestCase {
            description: "a subquery keeps the row-reader refusal",
            sql: "(SELECT count(*) FROM customers) > 0",
            expected_refusal: Some(BEYOND_ROW.to_owned()),
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            check_query_filter(test_case.sql)
                .err()
                .map(|error| error.message),
            test_case.expected_refusal,
            "{}",
            test_case.description
        );
    }
}
