//! How the shop project's metrics and keys lower into the IR.

use sqlmetric::ir::models::{
    AggregateMetric, Entity, MetricDefinition, NonAdditiveDimension, SemanticModel, StageModifiers,
    WindowChoice,
};
use sqlmetric::ir::types::{Aggregation, Grain, Granularity, PeriodAgg, QueryFilters, TimeShift};

use crate::helpers::{metric, names, shop};
use crate::test_types::{DefinitionTestCase, KeyTestCase, StageTestCase};

#[test]
fn given_shop_stage_metrics_when_lowering_then_each_keeps_its_modifiers() {
    let project = shop();
    let test_cases = [
        StageTestCase {
            description: "an offset looks back a signed number of units",
            model: Some("orders"),
            metric: "revenue_last_year",
            expected_stage: StageModifiers {
                time_shift: Some(TimeShift::Offset {
                    periods: -1,
                    unit: Granularity::Year,
                }),
                ..StageModifiers::default()
            },
            expected_filters: Vec::new(),
        },
        StageTestCase {
            description: "a rolling window keeps its length and unit",
            model: Some("orders"),
            metric: "revenue_rolling_28d",
            expected_stage: StageModifiers {
                time_shift: Some(TimeShift::Rolling {
                    periods: 28,
                    unit: Granularity::Day,
                }),
                ..StageModifiers::default()
            },
            expected_filters: Vec::new(),
        },
        StageTestCase {
            description: "ytd is the year to date",
            model: Some("orders"),
            metric: "revenue_ytd",
            expected_stage: StageModifiers {
                time_shift: Some(TimeShift::ToDate(Granularity::Year)),
                ..StageModifiers::default()
            },
            expected_filters: Vec::new(),
        },
        StageTestCase {
            description: "an include grain keeps how it aggregates back",
            model: Some("orders"),
            metric: "average_daily_revenue",
            expected_stage: StageModifiers {
                grain: Some(Grain::Include {
                    dimensions: names(&["metric_time__day"]),
                    agg: Aggregation::Average,
                }),
                ..StageModifiers::default()
            },
            expected_filters: Vec::new(),
        },
        StageTestCase {
            description: "a share-of-total denominator excludes and drops the same dimension",
            model: None,
            metric: "revenue_all_channels",
            expected_stage: StageModifiers {
                grain: Some(Grain::Exclude(names(&["orders.channel"]))),
                query_filters: QueryFilters::Drop(names(&["orders.channel"])),
                time_shift: None,
                fill: None,
                period_agg: PeriodAgg::First,
            },
            expected_filters: Vec::new(),
        },
        StageTestCase {
            description: "replace drops every query filter and keeps its own",
            model: None,
            metric: "revenue_total",
            expected_stage: StageModifiers {
                grain: Some(Grain::KeepOnly(Vec::new())),
                query_filters: QueryFilters::Replace,
                time_shift: None,
                fill: None,
                period_agg: PeriodAgg::First,
            },
            expected_filters: names(&["orders.status <> 'cancelled'"]),
        },
        StageTestCase {
            description: "a plain filter on a stage keeps the query's filters too",
            model: None,
            metric: "web_revenue",
            expected_stage: StageModifiers::default(),
            expected_filters: names(&["orders.channel = 'web'"]),
        },
    ];
    for test_case in test_cases {
        let found = metric(&project, test_case.model, test_case.metric);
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
    }
}

#[test]
fn given_shop_metrics_when_lowering_then_each_keeps_its_definition() {
    let project = shop();
    let test_cases = [
        DefinitionTestCase {
            description: "a percentile keeps its fraction",
            model: Some("orders"),
            metric: "p90_order_value",
            expected_definition: MetricDefinition::Aggregate(AggregateMetric {
                agg: Aggregation::Percentile {
                    percentile: 0.9,
                    discrete: false,
                    approximate: false,
                },
                expr: "net_amount".to_owned(),
                time_dimension: None,
                non_additive: None,
            }),
        },
        DefinitionTestCase {
            description: "a semi-additive metric defaults its expression to its name",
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
        },
        DefinitionTestCase {
            description: "an expression metric keeps its SQL",
            model: None,
            metric: "conversion_rate",
            expected_definition: MetricDefinition::Expression {
                expr: "orders.order_count / sessions.session_count".to_owned(),
            },
        },
        DefinitionTestCase {
            description: "a stage metric names the metric it reads",
            model: Some("orders"),
            metric: "revenue_ytd",
            expected_definition: MetricDefinition::Stage {
                metric: "revenue".to_owned(),
            },
        },
    ];
    for test_case in test_cases {
        let found = metric(&project, test_case.model, test_case.metric);
        assert_eq!(
            found.definition, test_case.expected_definition,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_shop_entities_when_lowering_then_keys_keep_their_columns_in_order() {
    let project = shop();
    let test_cases = [
        KeyTestCase {
            description: "a composite key keeps its column order",
            model: "order_items",
            entity: "order_line",
            expected_key: vec!["order_id", "line_number"],
        },
        KeyTestCase {
            description: "a three-column key keeps all three",
            model: "inventory",
            entity: "stock_position",
            expected_key: vec!["product_id", "store_id", "snapshot_date"],
        },
        KeyTestCase {
            description: "a role keeps its own column",
            model: "orders",
            entity: "ship_to",
            expected_key: vec!["ship_address_id"],
        },
    ];
    for test_case in test_cases {
        let model: Option<&SemanticModel> = project
            .semantic_models
            .iter()
            .find(|model| model.name == test_case.model);
        let entity: Option<&Entity> = model.and_then(|model| {
            model
                .entities
                .iter()
                .find(|entity| entity.name == test_case.entity)
        });
        let key: Option<Vec<&str>> =
            entity.map(|entity| entity.key.iter().map(String::as_str).collect());
        assert_eq!(
            key,
            Some(test_case.expected_key),
            "{}",
            test_case.description
        );
    }
}
