//! Which statements dev plans as a client prepares them: only queries calling a set-returning function, whose rows datafusion-postgres would otherwise describe as lists.

use datafusion::arrow::datatypes::DataType;
use datafusion::prelude::SessionContext;
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::Parser;

use crate::dev::_helpers::postgres::statement_guard::set_returning_plan;

use test_types::ParsedStatementTestCase;

#[path = "test_types.rs"]
mod test_types;

#[test]
fn given_a_prepared_statement_when_parsed_then_dev_plans_only_one_calling_a_set_returning_function()
{
    let session: SessionContext = SessionContext::new();
    let test_cases = [
        ParsedStatementTestCase {
            description: "a query calling no set-returning function is planned by datafusion-postgres",
            sql: "SELECT 1 AS one",
            expected_first_column_type: None,
        },
        ParsedStatementTestCase {
            description: "generate_series as a table, which DataFusion answers as rows, is planned by datafusion-postgres",
            sql: "SELECT * FROM generate_series(1, 3)",
            expected_first_column_type: None,
        },
        ParsedStatementTestCase {
            description: "the functions' names as text or a column's name call nothing",
            sql: "SELECT 'generate_series(1, 3)' AS generate_subscripts",
            expected_first_column_type: None,
        },
        ParsedStatementTestCase {
            description: "unnest, which DataFusion answers as rows itself, is planned by datafusion-postgres",
            sql: "SELECT unnest(ARRAY[1, 2]) AS u",
            expected_first_column_type: None,
        },
        ParsedStatementTestCase {
            description: "a statement other than a query is planned by datafusion-postgres",
            sql: "SHOW search_path",
            expected_first_column_type: None,
        },
        ParsedStatementTestCase {
            description: "generate_series in a SELECT list is planned with its rows, integers as PostgreSQL types them",
            sql: "SELECT generate_series(1, 3) AS i",
            expected_first_column_type: Some(DataType::Int32),
        },
        ParsedStatementTestCase {
            description: "a call in a subquery, in any case, is planned with its rows",
            sql: "SELECT i FROM (SELECT Generate_Series(1, 3000000000) AS i) AS s",
            expected_first_column_type: Some(DataType::Int64),
        },
    ];
    for test_case in test_cases {
        let statement = Parser::parse_sql(&PostgreSqlDialect {}, test_case.sql)
            .expect("the statement parses")
            .remove(0);
        let planned: Option<DataType> =
            futures::executor::block_on(set_returning_plan(&statement, &session)).map(|plan| {
                plan.expect("the statement plans")
                    .schema()
                    .field(0)
                    .data_type()
                    .clone()
            });
        assert_eq!(
            planned, test_case.expected_first_column_type,
            "{}",
            test_case.description
        );
    }
}
