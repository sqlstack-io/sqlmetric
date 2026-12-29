//! How the shop project's MetricFlow manifest lowers into the IR.

use sqlmetric::ir::models::{
    AggregateMetric, MetricDefinition, NonAdditiveDimension, SemanticModel, SemanticProject,
    SemanticView, StageModifiers, WindowChoice,
};
use sqlmetric::ir::types::{Aggregation, Granularity, TimeShift};

use crate::helpers::{manifest, metric, names, shifted, shop, stage};
use crate::test_types::{
    AggregationTestCase, MetadataTestCase, MetricTestCase, ModelTestCase, ViewTestCase,
};

#[test]
fn given_dbt_artifacts_when_loading_then_only_matching_relations_supply_consistent_types() {
    let test_cases = [
        MetadataTestCase {
            description: "catalog fills the model and agrees with the spine",
            catalog_type: "DATE",
            amount_type: "DECIMAL(18,2)",
            expected_result: Ok(("BIGINT", "DATE")),
        },
        MetadataTestCase {
            description: "a change in decimal scale conflicts",
            catalog_type: "DATE",
            amount_type: "DECIMAL(18,3)",
            expected_result: Err("decimal(18, 2) and DECIMAL(18,3)"),
        },
        MetadataTestCase {
            description: "the declared spine disagrees with the catalog",
            catalog_type: "INTEGER",
            amount_type: "DECIMAL(18,2)",
            expected_result: Err("DATE and INTEGER"),
        },
    ];
    let dir = tempfile::tempdir().expect("directory");
    let path = dir.path().join("semantic_manifest.json");
    std::fs::copy(
        crate::helpers::tests_root().join("projects/shop_metricflow/semantic_manifest.json"),
        &path,
    )
    .expect("copy manifest");
    let declared = serde_json::json!({"nodes": {
        "orders": {"database":"shop","schema":"main_marts","alias":"fct_orders","columns":{"net_amount":{"data_type":"decimal(18, 2)"}}},
        "spine": {"database":"shop","schema":"main_marts","alias":"metricflow_time_spine","columns":{"date_day":{"data_type":"DATE"}}},
        "other": {"database":"other","schema":"main_marts","alias":"fct_orders","columns":{"order_id":{"data_type":"VARCHAR"}}}
    }});
    std::fs::write(dir.path().join("manifest.json"), declared.to_string()).expect("declarations");
    for test_case in test_cases {
        let catalog = serde_json::json!({"nodes": {
            "spine":{"metadata":{"database":"shop","schema":"main_marts","name":"metricflow_time_spine"},"columns":{"date_day":{"type":test_case.catalog_type}}},
            "orders":{"metadata":{"database":"SHOP","schema":"main_marts","name":"FCT_ORDERS"},"columns":{"order_id":{"type":"BIGINT"},"net_amount":{"type":test_case.amount_type}}}
        }});
        let file = dir.path().join("catalog.json");
        std::fs::write(&file, catalog.to_string()).expect("catalog");
        let result = sqlmetric::load_manifest(&path)
            .map(|loaded| {
                let orders = loaded
                    .project
                    .semantic_models
                    .iter()
                    .find(|m| m.name == "orders")
                    .expect("orders");
                let id = orders
                    .columns
                    .as_ref()
                    .expect("columns")
                    .iter()
                    .find(|column| column.name == "order_id")
                    .expect("order id");
                (
                    id.data_type.clone().expect("id type"),
                    loaded
                        .project
                        .time_spine
                        .expect("spine")
                        .data_type
                        .expect("spine type"),
                )
            })
            .map_err(|error| error.to_string());
        assert_eq!(
            result
                .as_ref()
                .map(|(id, spine)| (id.as_str(), spine.as_str()))
                .map_err(|message| message.rsplit(": ").next().expect("reason")),
            test_case.expected_result,
            "{}: {result:?}",
            test_case.description
        );
    }
}

#[test]
fn given_the_shop_manifest_when_lowering_metrics_then_each_type_becomes_its_ir() {
    let project = shop();
    let not_cancelled = names(&["order__status <> 'cancelled'"]);
    let test_cases = [
        MetricTestCase {
            description: "a measure is a hidden base metric of its model",
            model: Some("orders"),
            metric: "order_total",
            expected_definition: MetricDefinition::Aggregate(AggregateMetric {
                agg: Aggregation::Sum,
                expr: "net_amount".to_owned(),
                time_dimension: None,
                non_additive: None,
            }),
            expected_stage: StageModifiers::default(),
            expected_filters: Vec::new(),
            expected_hidden: true,
        },
        MetricTestCase {
            description: "a semi-additive measure keeps its window choice and groupings",
            model: Some("inventory"),
            metric: "units_on_hand",
            expected_definition: MetricDefinition::Aggregate(AggregateMetric {
                agg: Aggregation::Sum,
                expr: "units_on_hand".to_owned(),
                time_dimension: None,
                non_additive: Some(NonAdditiveDimension {
                    dimension: "snapshot_date".to_owned(),
                    keep: WindowChoice::Max,
                    window_groupings: names(&["product", "store"]),
                }),
            }),
            expected_stage: StageModifiers::default(),
            expected_filters: Vec::new(),
            expected_hidden: true,
        },
        MetricTestCase {
            description: "a simple metric reads its measure with its template filter translated",
            model: None,
            metric: "revenue",
            expected_definition: stage("orders.order_total"),
            expected_stage: StageModifiers::default(),
            expected_filters: not_cancelled.clone(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a measure's own filter joins the metric's filters",
            model: None,
            metric: "order_count",
            expected_definition: stage("orders.orders_placed"),
            expected_stage: StageModifiers::default(),
            expected_filters: not_cancelled.clone(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a list of filters keeps every one",
            model: None,
            metric: "web_revenue",
            expected_definition: stage("orders.order_total"),
            expected_stage: StageModifiers::default(),
            expected_filters: names(&["order__status <> 'cancelled'", "order__channel = 'web'"]),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "grain_to_date is a to-date window",
            model: None,
            metric: "revenue_ytd",
            expected_definition: stage("orders.order_total"),
            expected_stage: shifted(TimeShift::ToDate(Granularity::Year)),
            expected_filters: not_cancelled.clone(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a window is a rolling window",
            model: None,
            metric: "revenue_rolling_28d",
            expected_definition: stage("orders.order_total"),
            expected_stage: shifted(TimeShift::Rolling {
                periods: 28,
                unit: Granularity::Day,
            }),
            expected_filters: not_cancelled.clone(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a cumulative metric without a window runs from the first row",
            model: None,
            metric: "revenue_to_date",
            expected_definition: stage("orders.order_total"),
            expected_stage: shifted(TimeShift::Cumulative),
            expected_filters: not_cancelled,
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a ratio divides as doubles and never by zero, as MetricFlow does",
            model: None,
            metric: "average_order_value",
            expected_definition: MetricDefinition::Expression {
                expr: "CAST(revenue AS DOUBLE) / CAST(NULLIF(order_count, 0) AS DOUBLE)".to_owned(),
            },
            expected_stage: StageModifiers::default(),
            expected_filters: Vec::new(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "a filtered ratio input becomes a hidden stage the ratio reads",
            model: None,
            metric: "web_order_revenue__numerator",
            expected_definition: stage("revenue"),
            expected_stage: StageModifiers::default(),
            expected_filters: names(&["order__channel = 'web'"]),
            expected_hidden: true,
        },
        MetricTestCase {
            description: "a derived metric reads an offset input under its alias's hidden stage",
            model: None,
            metric: "revenue_yoy_growth",
            expected_definition: MetricDefinition::Expression {
                expr: "(revenue - revenue_yoy_growth__revenue_ly) / revenue_yoy_growth__revenue_ly"
                    .to_owned(),
            },
            expected_stage: StageModifiers::default(),
            expected_filters: Vec::new(),
            expected_hidden: false,
        },
        MetricTestCase {
            description: "an offset window looks back by its count",
            model: None,
            metric: "revenue_yoy_growth__revenue_ly",
            expected_definition: stage("revenue"),
            expected_stage: shifted(TimeShift::Offset {
                periods: -1,
                unit: Granularity::Year,
            }),
            expected_filters: Vec::new(),
            expected_hidden: true,
        },
    ];
    for test_case in test_cases {
        let found = metric(&project, test_case.model, test_case.metric);
        assert_eq!(
            found.definition, test_case.expected_definition,
            "{}",
            test_case.description
        );
        assert_eq!(
            found.stage, test_case.expected_stage,
            "{}",
            test_case.description
        );
        assert_eq!(
            found.filters, test_case.expected_filters,
            "{}",
            test_case.description
        );
        assert_eq!(
            found.hidden, test_case.expected_hidden,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_the_shop_manifest_when_lowering_models_then_relations_validity_and_defaults_carry_over() {
    let project = shop();
    let test_cases = [
        ModelTestCase {
            description: "a fact model keeps dbt's relation and its agg_time_dimension",
            model: "orders",
            expected_relation: "\"shop\".\"main_marts\".\"fct_orders\"",
            expected_validity: None,
            expected_default_time: Some("ordered_at"),
        },
        ModelTestCase {
            description: "a slowly changing model's validity dimensions become its validity window",
            model: "customer_plans",
            expected_relation: "\"shop\".\"main_marts\".\"dim_customer_plans\"",
            expected_validity: Some(("valid_from", "valid_to")),
            expected_default_time: None,
        },
    ];
    for test_case in test_cases {
        let model: Option<&SemanticModel> = project
            .semantic_models
            .iter()
            .find(|model| model.name == test_case.model);
        let relation: Option<&str> = model.map(|model| model.relation.as_str());
        let validity: Option<(&str, &str)> = model
            .and_then(|model| model.validity.as_ref())
            .map(|validity| (validity.start.as_str(), validity.end.as_str()));
        let default_time: Option<&str> =
            model.and_then(|model| model.default_time_dimension.as_deref());
        assert_eq!(
            relation,
            Some(test_case.expected_relation),
            "{}",
            test_case.description
        );
        assert_eq!(
            validity, test_case.expected_validity,
            "{}",
            test_case.description
        );
        assert_eq!(
            default_time, test_case.expected_default_time,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_the_shop_manifest_when_lowering_saved_queries_then_group_bys_become_dimensions() {
    let project = shop();
    let test_cases = [ViewTestCase {
        description: "time dimensions take their grain and entity paths lead the dimension",
        view: "sales",
        expected_dimensions: names(&[
            "metric_time__day",
            "order__channel",
            "order__status",
            "customer__region__region_name",
            "customer__plan_tier",
            "store__store_format",
        ]),
        expected_filters: names(&["customer__is_employee = false"]),
    }];
    for test_case in test_cases {
        let view: Option<&SemanticView> = project
            .views
            .iter()
            .find(|view| view.name == test_case.view);
        let dimensions: Option<&[String]> = view.map(|view| view.dimensions.as_slice());
        let filters: Option<&[String]> = view.map(|view| view.default_filters.as_slice());
        assert_eq!(
            dimensions,
            Some(test_case.expected_dimensions.as_slice()),
            "{}",
            test_case.description
        );
        assert_eq!(
            filters,
            Some(test_case.expected_filters.as_slice()),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_metricflow_metrics_when_asking_their_aggregation_then_a_simple_metric_takes_its_measures()
{
    let project: SemanticProject = manifest("manifests/metricflow/simple_manifest.json").project;
    let test_cases = [
        AggregationTestCase {
            description: "a simple metric over a max measure, a stage reading the measure",
            reference: "max_booking_value",
            expected_aggregation: Some(Aggregation::Max),
        },
        AggregationTestCase {
            description: "a simple metric over a min measure",
            reference: "min_booking_value",
            expected_aggregation: Some(Aggregation::Min),
        },
        AggregationTestCase {
            description: "a ratio metric",
            reference: "booking_fees_per_booker",
            expected_aggregation: None,
        },
        AggregationTestCase {
            description: "a cumulative metric, which shifts its measure's time window",
            reference: "trailing_2_months_revenue",
            expected_aggregation: None,
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            sqlmetric::metric_aggregation(&project, test_case.reference),
            test_case.expected_aggregation,
            "{}",
            test_case.description
        );
    }
}
