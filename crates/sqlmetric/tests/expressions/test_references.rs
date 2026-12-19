//! The names expressions read.

use sqlmetric::expressions::main::expression_references::expression_references;

use crate::test_types::ReferenceTestCase;

#[test]
fn given_sql_when_reading_references_then_dotted_names_stay_whole() {
    let test_cases = [
        ReferenceTestCase {
            description: "a three-part name, a two-part name, a quoted name and a name inside an aggregate",
            sql: "marts.fct_orders.order_count / coalesce(s.session_count, \"Visits\") + count(distinct x)",
            expected_names: Some(vec![
                "marts.fct_orders.order_count",
                "s.session_count",
                "Visits",
                "x",
            ]),
        },
        ReferenceTestCase {
            description: "string literals and function names are not references",
            sql: "date_trunc('month', ordered_at) = 'status'",
            expected_names: Some(vec!["ordered_at"]),
        },
        ReferenceTestCase {
            description: "an unfinished expression is not SQL",
            sql: "revenue /",
            expected_names: None,
        },
    ];
    for test_case in test_cases {
        let names: Option<Vec<String>> =
            expression_references(test_case.sql).ok().map(|references| {
                references
                    .iter()
                    .map(|reference| reference.dotted())
                    .collect()
            });
        let names: Option<Vec<&str>> = names
            .as_ref()
            .map(|names| names.iter().map(String::as_str).collect());
        assert_eq!(names, test_case.expected_names, "{}", test_case.description);
    }
}
