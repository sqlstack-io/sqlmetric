//! Every warehouse SQLBabel records for DuckDB input must be recognized.

use serde_aux::prelude::serde_introspect;
use sqlbabel_policy::policy::models::DuckdbTarget;
use sqlmetric::planner::models::PlannedQuery;
use sqlmetric::planner::types::Dialect;

use crate::test_types::DialectTestCase;

#[test]
fn given_sqlbabel_duckdb_targets_when_compiling_then_each_dialect_is_available() {
    let test_cases = [DialectTestCase {
        description: "each DuckDB target writes a constant or reports work in progress",
        sql: "SELECT 1 AS n",
        expected_missing: vec![],
    }];
    for test_case in test_cases {
        let planned = PlannedQuery {
            sql: test_case.sql.to_owned(),
            columns: vec!["n".to_owned()],
            metrics: vec!["n".to_owned()],
            reads: Vec::new(),
            declared: Default::default(),
        };
        let targets = serde_introspect::<DuckdbTarget>();
        assert!(!targets.is_empty(), "{}", test_case.description);
        let missing: Vec<_> = targets
            .iter()
            .copied()
            .filter(|name| {
                serde_json::from_value::<Dialect>((*name).into()).map_or(true, |dialect| {
                    sqlmetric::to_dialect(&planned, dialect).map(|_| ())
                        != sqlmetric::check_dialect(dialect)
                })
            })
            .collect();
        assert_eq!(
            missing, test_case.expected_missing,
            "{}: missing DuckDB targets: {missing:?}",
            test_case.description
        );
    }
}
