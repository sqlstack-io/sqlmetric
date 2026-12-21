//! Which planned queries read the clock, randomness or the session, so their answers may not be kept.

use sqlmetric::reads_volatile;

use crate::test_types::ReadsVolatileTestCase;

#[test]
fn given_planned_sql_when_checked_then_only_reads_beyond_its_data_are_volatile() {
    let test_cases = [
        ReadsVolatileTestCase {
            description: "an aggregate over data with date literals",
            sql: "SELECT channel, SUM(net_amount) FROM marts.fct_orders WHERE ordered_at >= DATE '2024-01-01' GROUP BY 1",
            expected_volatile: false,
        },
        ReadsVolatileTestCase {
            description: "columns named like clock and session functions",
            sql: "SELECT now_open, today_count, user_id FROM marts.fct_orders",
            expected_volatile: false,
        },
        ReadsVolatileTestCase {
            description: "a project filter on the current date, written without parentheses",
            sql: "SELECT COUNT(*) FROM marts.fct_orders WHERE ordered_at >= current_date - INTERVAL 30 DAY",
            expected_volatile: true,
        },
        ReadsVolatileTestCase {
            description: "the clock deep inside a subquery",
            sql: "SELECT * FROM (SELECT DATE_TRUNC('month', now()) AS month) AS m",
            expected_volatile: true,
        },
        ReadsVolatileTestCase {
            description: "a random sample",
            sql: "SELECT * FROM marts.fct_orders WHERE random() < 0.1",
            expected_volatile: true,
        },
        ReadsVolatileTestCase {
            description: "the session's user",
            sql: "SELECT * FROM marts.fct_orders WHERE owner = current_user",
            expected_volatile: true,
        },
        ReadsVolatileTestCase {
            description: "SQL that does not parse",
            sql: "SELECT FROM WHERE (",
            expected_volatile: true,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            reads_volatile(test_case.sql),
            test_case.expected_volatile,
            "{}",
            test_case.description
        );
    }
}
