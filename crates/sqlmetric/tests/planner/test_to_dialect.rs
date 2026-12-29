//! Every warehouse SQLBabel records for DuckDB input must be recognized.

use serde_aux::prelude::serde_introspect;
use sqlbabel_policy::policy::models::DuckdbTarget;
use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::{Column, Origin, SemanticModel, SemanticProject, TimeSpine};
use sqlmetric::ir::types::{Granularity, Materialization, ProjectFormat};
use sqlmetric::planner::models::{DialectSql, MetricQuery, PlannedExport, PlannedQuery};
use sqlmetric::planner::types::{Dialect, Planning};

use crate::helpers::query;
use crate::test_types::{
    AliasTestCase, CollisionTestCase, DialectTestCase, PhysicalTestCase, SourceKeyTestCase,
    SpineTestCase,
};

#[test]
fn given_an_embedder_when_building_a_plan_then_public_constructors_preserve_its_fields() {
    let test_cases = [AliasTestCase {
        description: "an unmapped DuckDB result",
        label: "sales.total",
        expected_field: "sales.total",
    }];
    for test_case in test_cases {
        let mut project = SemanticProject::new(ProjectFormat::Native);
        let origin = Origin {
            file: "sales.toml".into(),
            item: "sales".into(),
        };
        let mut model = SemanticModel::new("sales".into(), "marts.sales".into(), origin);
        model.columns = Some(vec![Column::new("amount".into(), Some("BIGINT".into()))]);
        project.semantic_models.push(model);
        project.time_spine = Some(TimeSpine::new(
            "dates".into(),
            "day".into(),
            Granularity::Day,
        ));
        let SemanticProject {
            semantic_models,
            time_spine,
            ..
        } = project;
        let SemanticModel {
            relation,
            columns,
            columns_partial,
            ..
        } = &semantic_models[0];
        let Column {
            name, data_type, ..
        } = &columns.as_ref().expect("declared columns")[0];
        let TimeSpine {
            column,
            data_type: spine_type,
            ..
        } = time_spine.expect("dates");
        assert!(!columns_partial && spine_type.is_none());
        assert_eq!(column, "day");
        assert_eq!(data_type.as_deref(), Some("BIGINT"));
        let MetricQuery { metrics, .. } = MetricQuery::new(vec![test_case.label.into()], vec![]);
        let plan = PlannedQuery::new(
            format!(
                "SELECT sum({name}) AS \"{}\" FROM {relation}",
                test_case.label
            ),
            metrics.clone(),
            metrics,
            vec![relation.clone()],
        );
        let export = PlannedExport::new(
            "daily".into(),
            ("totals".into(), Materialization::View),
            plan,
            vec![],
        );
        let PlannedExport { query, .. } = export;
        let PlannedQuery { sql, columns, .. } = &query;
        let written = DialectSql::new(Dialect::Duckdb, vec![], sql.clone());
        let DialectSql { output_mapping, .. } = &written;
        assert!(output_mapping.is_empty());
        assert_eq!(
            columns,
            &[test_case.expected_field],
            "{}",
            test_case.description
        );
        assert_eq!(
            written,
            sqlmetric::to_dialect(&query, Dialect::Duckdb).expect("original SQL")
        );
    }
}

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
        let mut planned = PlannedQuery::new(
            "SELECT amount FROM shop.sales".to_owned(),
            vec!["amount".to_owned()],
            vec!["amount".to_owned()],
            test_case
                .names
                .iter()
                .map(|name| (*name).to_owned())
                .collect(),
        );
        planned.declared = test_case
            .names
            .iter()
            .map(|name| {
                (
                    (*name).to_owned(),
                    vec![("amount".to_owned(), "INTEGER".to_owned())],
                )
            })
            .collect();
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
fn given_client_aliases_when_compiling_then_each_statement_keeps_its_own_mapping() {
    let test_cases = [
        AliasTestCase {
            description: "mixed separators",
            label: "sum:orders.revenue:ok",
            expected_field: "sum__orders__revenue__ok",
        },
        AliasTestCase {
            description: "colon-only alias",
            label: "cnt:sales_A1:ok",
            expected_field: "cnt:sales_A1:ok",
        },
        AliasTestCase {
            description: "same query for a different source",
            label: "cnt:sales_B2:ok",
            expected_field: "cnt:sales_B2:ok",
        },
    ];
    for test_case in test_cases {
        let label = test_case.label;
        let mut planned = PlannedQuery::new(
            format!("SELECT amount AS \"{label}\" FROM sales"),
            vec![label.to_owned()],
            vec![],
            vec!["sales".to_owned()],
        );
        planned.declared = [(
            "sales".to_owned(),
            vec![("amount".to_owned(), "BIGINT".to_owned())],
        )]
        .into();
        let written = sqlmetric::to_dialect(&planned, Dialect::Bigquery).expect("mapped alias");
        let json = sqlmetric::render_compiled(
            &planned,
            &written,
            sqlmetric::render::types::OutputFormat::Json,
        );
        let result: serde_json::Value = serde_json::from_str(&json).expect("compiled query");
        assert_eq!(
            result["columns"],
            serde_json::json!([label]),
            "{}",
            test_case.description
        );
        let expected_mapping = (label != test_case.expected_field)
            .then(|| serde_json::json!({(label): test_case.expected_field}));
        assert_eq!(
            result.get("output_mapping"),
            expected_mapping.as_ref(),
            "{}",
            test_case.description
        );
        assert!(
            written.sql.contains(test_case.expected_field),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_clashing_labels_when_writing_bigquery_then_both_are_named() {
    let test_cases = [
        CollisionTestCase {
            description: "client alias and unchanged field",
            labels: ["sum:orders.revenue:ok", "sum__orders__revenue__ok"],
            expected_code: DiagnosticCode::Untranslatable,
        },
        CollisionTestCase {
            description: "colon and dot with different case",
            labels: ["Order:channel.id", "order.channel.id"],
            expected_code: DiagnosticCode::Untranslatable,
        },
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
        let planned = PlannedQuery::new(
            format!("SELECT 1 AS \"{left}\", 2 AS \"{right}\""),
            vec![left.to_owned(), right.to_owned()],
            vec![],
            vec![],
        );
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
        .map(|(name, kind)| Column::new(name.to_owned(), Some(kind.to_owned())))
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
        let planned = PlannedQuery::new(
            test_case.sql.to_owned(),
            vec!["n".to_owned()],
            vec!["n".to_owned()],
            Vec::new(),
        );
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
