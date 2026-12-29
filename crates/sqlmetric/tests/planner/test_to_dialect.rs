//! Every warehouse SQLBabel records for DuckDB input must be recognized.

use serde_aux::prelude::serde_introspect;
use sqlbabel_policy::policy::models::DuckdbTarget;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::Column;
use sqlmetric::planner::models::PlannedQuery;
use sqlmetric::planner::types::{Dialect, Planning};

use crate::helpers::query;
use crate::test_types::{DialectTestCase, PhysicalTestCase, SourceKeyTestCase, SpineTestCase};

#[test]
fn given_ambiguous_target_names_when_translating_then_the_refusal_names_the_sources() {
    let test_cases = [
        SourceKeyTestCase {
            description: "identical declarations still collide",
            names: &[r#""shop"."sales""#, "shop.sales"],
            expected_reason: "both match",
        },
        SourceKeyTestCase {
            description: "a quoted dot is not a separator",
            names: &[r#""shop.sales""#],
            expected_reason: "plain target",
        },
    ];
    for test_case in test_cases {
        let planned = PlannedQuery {
            sql: "SELECT amount FROM shop.sales".to_owned(),
            columns: vec!["amount".to_owned()],
            metrics: vec!["amount".to_owned()],
            order_by: Vec::new(),
            limit: None,
            order_from: None,
            reads: test_case
                .names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
            declared: test_case
                .names
                .iter()
                .map(|name| {
                    (
                        (*name).to_owned(),
                        vec![("amount".to_owned(), "INTEGER".to_owned())],
                    )
                })
                .collect(),
            physical_relations: Default::default(),
        };
        for dialect in [Dialect::Snowflake, Dialect::Bigquery, Dialect::Databricks] {
            let error =
                sqlmetric::planner::main::translate::translate(&planned, dialect, Planning::Target)
                    .expect_err("ambiguous source");
            assert!(
                error.message.contains(test_case.expected_reason),
                "{}: {error:?}",
                test_case.description
            );
            for name in test_case.names {
                assert!(
                    error.message.contains(name),
                    "{}: {error:?}",
                    test_case.description
                );
            }
        }
    }
}

#[test]
fn given_metricflow_paths_when_reordering_semantic_sql_then_only_explicit_names_survive() {
    let test_cases = [
        PhysicalTestCase {
            description: "the physical spelling is independent of the logical path",
            schema: Some("SalesDb"),
            expected_path: Some(["SalesDb", "Orders"]),
        },
        PhysicalTestCase {
            description: "a missing schema never falls back to the last two logical parts",
            schema: None,
            expected_path: None,
        },
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/projects/shop_metricflow");
    let mut data: serde_json::Value = serde_json::from_slice(
        &std::fs::read(root.join("semantic_manifest.json")).expect("manifest"),
    )
    .expect("JSON");
    let directory = tempfile::tempdir().expect("directory");
    let file = directory.path().join("semantic_manifest.json");
    for test_case in test_cases {
        let node = &mut data["semantic_models"][0]["node_relation"];
        node["schema_name"] = serde_json::json!(test_case.schema);
        node["alias"] = serde_json::json!("Orders");
        std::fs::write(&file, data.to_string()).expect("write manifest");
        let project = sqlmetric::load_manifest(&file).expect("load").project;
        let plan = sqlmetric::plan_sql(
            &project,
            "SELECT revenue, order__channel FROM sales GROUP BY 2",
            &Default::default(),
        )
        .expect("plan");
        let key = r#""shop"."main_marts"."fct_orders""#;
        assert!(
            plan.reads.iter().any(|read| read == key),
            "{}",
            test_case.description
        );
        assert_eq!(
            plan.physical_relations
                .get(key)
                .map(|[db, table]| [db.as_str(), table.as_str()]),
            test_case.expected_path,
            "{}",
            test_case.description
        );
        let wire: serde_json::Value =
            serde_json::from_slice(&serde_json::to_vec(&plan).expect("serialize")).expect("JSON");
        assert!(
            wire.get("physical_relations").is_none(),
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
        sqlmetric::plan_query(&project, &request).expect("DuckDB ignores spine hints");
        let result = Planning::Warehouse.plan_query(&project, &request);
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
            order_by: Vec::new(),
            limit: None,
            order_from: None,
            reads: Vec::new(),
            declared: Default::default(),
            physical_relations: Default::default(),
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
