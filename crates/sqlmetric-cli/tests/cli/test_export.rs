//! `sqlmetric compile --view <view> --export`: the statements that materialize a view, run on the shop warehouse.

use std::path::PathBuf;

use crate::helpers::{
    canonical, edited, manifest_with, parity_query, project, recorded_answer, relation_csv,
    shop_warehouse, sqlmetric, sqlmetric_in_tests,
};
use crate::test_types::{
    AddedExport, ExactRunTestCase, ExportParityTestCase, ProjectSource, ShopEdit,
};

#[test]
fn given_a_saved_query_with_an_export_when_its_statements_run_then_the_relation_holds_metricflow_rows()
 {
    let test_cases = [
        ExportParityTestCase {
            description: "sales exports as the table its manifest names, offsets and SCD joins included",
            view: "sales",
            added_export: None,
            expected_relation: "\"bi_exports\".\"sales\"",
            expected_table_type: "BASE TABLE",
            expected_reads: &[
                "\"shop\".\"main_marts\".\"dim_customer_plans\"",
                "\"shop\".\"main_marts\".\"dim_customers\"",
                "\"shop\".\"main_marts\".\"dim_regions\"",
                "\"shop\".\"main_marts\".\"dim_stores\"",
                "\"shop\".\"main_marts\".\"fct_orders\"",
                "\"shop\".\"main_marts\".\"metricflow_time_spine\"",
            ],
            expected_answer: "metricflow/sales_saved_query.csv",
        },
        ExportParityTestCase {
            description: "finance exports as a view over two facts",
            view: "finance",
            added_export: Some(("view", Some("bi_exports"), "finance")),
            expected_relation: "\"bi_exports\".\"finance\"",
            expected_table_type: "VIEW",
            expected_reads: &[
                "\"shop\".\"main_marts\".\"fct_orders\"",
                "\"shop\".\"main_marts\".\"fct_refunds\"",
            ],
            expected_answer: "metricflow/finance_saved_query.csv",
        },
        ExportParityTestCase {
            description: "merchandising exports under its alias, as a table in the default schema when the export names none",
            view: "merchandising",
            added_export: Some(("table", None, "merchandising_daily")),
            expected_relation: "\"merchandising_daily\"",
            expected_table_type: "BASE TABLE",
            expected_reads: &[
                "\"shop\".\"main_marts\".\"dim_products\"",
                "\"shop\".\"main_marts\".\"fct_inventory_daily\"",
                "\"shop\".\"main_marts\".\"fct_order_items\"",
            ],
            expected_answer: "metricflow/merchandising_saved_query.csv",
        },
    ];
    let directory = tempfile::tempdir().expect("temporary directory");
    let added: Vec<(&str, AddedExport)> = test_cases
        .iter()
        .filter_map(|test_case| {
            test_case
                .added_export
                .map(|export| (test_case.view, export))
        })
        .collect();
    let manifest: String = manifest_with(directory.path(), &added)
        .display()
        .to_string();
    let warehouse = shop_warehouse();
    let target: PathBuf = warehouse.path().join("shop.duckdb");
    for test_case in test_cases {
        let (code, stdout, stderr) = sqlmetric_in_tests(&[
            "--manifest",
            &manifest,
            "compile",
            "--view",
            test_case.view,
            "--export",
            "--json",
        ]);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        let planned: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
        assert_eq!(
            planned["relation"], test_case.expected_relation,
            "{}",
            test_case.description
        );
        assert_eq!(
            planned["reads"],
            serde_json::json!(test_case.expected_reads),
            "{}: every relation its metrics and dimensions join, which a scheduler rebuilds it after",
            test_case.description
        );
        let statements: Vec<&str> = planned["statements"]
            .as_array()
            .expect("statements")
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect();
        let connection = duckdb::Connection::open(&target).expect("open the warehouse");
        for statement in &statements {
            connection
                .execute_batch(statement)
                .unwrap_or_else(|error| panic!("{}: {error}", test_case.description));
        }
        let table_type: String = connection
            .query_row(
                "SELECT table_type FROM information_schema.tables WHERE table_name = ?",
                [test_case
                    .expected_relation
                    .rsplit('.')
                    .next()
                    .unwrap_or_default()
                    .trim_matches('"')],
                |row| row.get(0),
            )
            .expect("the relation exists");
        assert_eq!(
            table_type, test_case.expected_table_type,
            "{}",
            test_case.description
        );
        let exported: String =
            relation_csv(&connection, test_case.expected_relation, directory.path());
        drop(connection);
        let query = parity_query(&format!("{}_saved_query", test_case.view));
        let answer: String = recorded_answer(test_case.expected_answer);
        assert_eq!(
            exported.lines().next(),
            answer.lines().next(),
            "{}: the columns, in order",
            test_case.description
        );
        assert_eq!(
            canonical(&query, &exported),
            answer,
            "{}",
            test_case.description
        );
        let (code, queried, stderr) = sqlmetric_in_tests(&[
            "--manifest",
            &manifest,
            "query",
            "--view",
            test_case.view,
            "--target",
            &target.display().to_string(),
            "--format",
            "csv",
        ]);
        assert_eq!(code, 0, "{}: {stderr}", test_case.description);
        assert_eq!(
            canonical(&query, &exported),
            canonical(&query, &queried),
            "{}: the export holds what query --view answers",
            test_case.description
        );
    }
}

#[test]
fn given_a_view_no_export_can_write_when_exporting_then_the_compile_names_why() {
    let test_cases = [
        ExactRunTestCase {
            description: "a view without an export",
            source: ProjectSource::default(),
            arguments: &["compile", "--view", "finance", "--export"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM016]: view \"finance\" declares no export; add export = { materialized = \"table\", schema = \"...\" }\n  --> semantic/views.toml (semantic_view.finance)\n",
        },
        ExactRunTestCase {
            description: "a view whose rls filters rows per caller",
            source: edited(ShopEdit {
                file: "semantic/views.toml",
                from: "rls = [\"customer__region__region_name = @@CTX:region\"]",
                to: "rls = [\"customer__region__region_name = @@CTX:region\"]\nexport = { materialized = \"table\", schema = \"bi_exports\" }",
            }),
            arguments: &["compile", "--view", "regional_sales", "--export"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM016]: view \"regional_sales\" filters rows per caller with rls or @@CTX, which an exported relation cannot; export a view that reads no caller context, and grant access to its relation in the warehouse\n  --> semantic/views.toml (semantic_view.regional_sales)\n",
        },
        ExactRunTestCase {
            description: "a view whose default filter reads the caller context",
            source: edited(ShopEdit {
                file: "semantic/views.toml",
                from: "dimensions = [\"metric_time\", \"orders.channel\"]\n",
                to: "dimensions = [\"metric_time\", \"orders.channel\"]\ndefault_filters = [\"orders.channel = @@CTX:channel\"]\nexport = { materialized = \"table\", schema = \"bi_exports\" }\n",
            }),
            arguments: &["compile", "--view", "finance", "--export"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM016]: view \"finance\" filters rows per caller with rls or @@CTX, which an exported relation cannot; export a view that reads no caller context, and grant access to its relation in the warehouse\n  --> semantic/views.toml (semantic_view.finance)\n",
        },
        ExactRunTestCase {
            description: "an export that would replace a model's relation",
            source: edited(ShopEdit {
                file: "semantic/views.toml",
                from: "[semantic_view.web_funnel]\n",
                to: "[semantic_view.fct_sessions]\nexport = { materialized = \"table\", schema = \"Marts\" }\n",
            }),
            arguments: &["compile", "--view", "fct_sessions", "--export"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM016]: view \"fct_sessions\" exports to \"fct_sessions\", which would replace relation marts.fct_sessions the project reads; export it under another schema or name\n  --> semantic/views.toml (semantic_view.fct_sessions)\n",
        },
        ExactRunTestCase {
            description: "--export without --view",
            source: ProjectSource::default(),
            arguments: &["compile", "--export"],
            expected_code: 64,
            expected_stdout: "",
            expected_stderr: "error: the following required arguments were not provided:\n  --view <VIEW>\n\nUsage: sqlmetric compile --view <VIEW> --export\n\nFor more information, try '--help'.\n",
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let (code, stdout, stderr) = sqlmetric(directory.path(), test_case.arguments);
        assert_eq!(
            (code, stdout.as_str(), stderr.as_str()),
            (
                test_case.expected_code,
                test_case.expected_stdout,
                test_case.expected_stderr
            ),
            "{}",
            test_case.description
        );
    }
}
