//! Every warehouse SQLBabel records for DuckDB input must be recognized.

use serde_aux::prelude::serde_introspect;
use sqlbabel_policy::policy::models::DuckdbTarget;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::Column;
use sqlmetric::planner::models::PlannedQuery;
use sqlmetric::planner::types::Dialect;

use crate::helpers::query;
use crate::test_types::{CollisionTestCase, DialectTestCase, SpineTestCase};

#[test]
fn given_clashing_labels_when_writing_bigquery_then_both_are_named() {
    let test_cases = [
        CollisionTestCase {
            description: "existing dimension",
            labels: ["order.channel", "order__channel"],
            expected_code: DiagnosticCode::Untranslatable,
        },
        CollisionTestCase {
            description: "two mapped labels",
            labels: ["a.b__c", "a__b.c"],
            expected_code: DiagnosticCode::Untranslatable,
        },
        CollisionTestCase {
            description: "case insensitive fields",
            labels: ["ORDER__channel", "order.channel"],
            expected_code: DiagnosticCode::Untranslatable,
        },
    ];
    for test_case in test_cases {
        let [left, right] = test_case.labels;
        let planned = PlannedQuery {
            sql: format!("SELECT 1 AS \"{left}\", 2 AS \"{right}\""),
            columns: vec![left.to_owned(), right.to_owned()],
            metrics: vec![],
            reads: vec![],
            declared: Default::default(),
        };
        let error =
            sqlmetric::to_dialect(&planned, Dialect::Bigquery).expect_err("ambiguous result");
        assert_eq!(
            error.code, test_case.expected_code,
            "{}",
            test_case.description
        );
        assert!(
            error.message.contains(left) && error.message.contains(right),
            "{}: {}",
            test_case.description,
            error.message
        );
        assert!(
            sqlmetric::to_dialect(&planned, Dialect::Snowflake)
                .expect("unchanged labels")
                .output_mapping
                .is_empty(),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_embedder_types_when_planning_then_only_temporal_spines_translate() {
    let test_cases = [
        SpineTestCase {
            description: "day",
            data_type: "DATE",
            expected_error: None,
        },
        SpineTestCase {
            description: "instant",
            data_type: "TIMESTAMP",
            expected_error: None,
        },
        SpineTestCase {
            description: "not a date",
            data_type: "VARCHAR",
            expected_error: Some(DiagnosticCode::UnknownType),
        },
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/projects/shop");
    let mut project = sqlmetric::load_project(&root).expect("native shop").project;
    let model = project
        .semantic_models
        .iter_mut()
        .find(|model| model.name == "orders")
        .expect("orders");
    model.columns = Some(
        [
            ("ordered_at", "TIMESTAMP"),
            ("net_amount", "DECIMAL(12, 2)"),
            ("status", "VARCHAR"),
        ]
        .into_iter()
        .map(|(name, kind)| Column {
            name: name.to_owned(),
            data_type: Some(kind.to_owned()),
        })
        .collect(),
    );
    let request = query(&["orders.revenue_last_year"], &["metric_time__month"], None);
    for test_case in test_cases {
        project.time_spine.as_mut().expect("spine").data_type =
            Some(test_case.data_type.to_owned());
        let result = sqlmetric::plan_query(&project, &request);
        assert_eq!(
            result.as_ref().err().map(|errors| errors[0].code),
            test_case.expected_error,
            "{}",
            test_case.description
        );
        for planned in result.iter() {
            for target in [Dialect::Snowflake, Dialect::Bigquery, Dialect::Databricks] {
                let written = sqlmetric::to_dialect(planned, target);
                assert!(
                    written.is_ok(),
                    "{} {target:?}: {written:?}",
                    test_case.description
                );
            }
        }
    }
}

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
