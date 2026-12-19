//! Dimension references in every style the shop project uses.

use sqlmetric::ir::types::Granularity;
use sqlmetric::resolve::main::resolve_dimension::resolve_dimension;
use sqlmetric::resolve::models::DimensionTarget;

use crate::helpers::{model, shop};
use crate::test_types::DimensionTestCase;

#[test]
fn given_orders_metrics_when_resolving_dimensions_then_each_style_names_its_model() {
    let project = shop();
    let test_cases = [
        DimensionTestCase {
            description: "an entity path walks customer then region",
            reference: "customer__region__region_name",
            expected_target: model("regions", "region_name", &["customer", "region"], None),
        },
        DimensionTestCase {
            description: "a role names the model it references",
            reference: "ship_to__country",
            expected_target: model("addresses", "country", &["ship_to"], None),
        },
        DimensionTestCase {
            description: "an entity path reaches a model keyed by a natural entity",
            reference: "customer__plan_tier",
            expected_target: model("customer_plans", "plan_tier", &["customer"], None),
        },
        DimensionTestCase {
            description: "a qualified time dimension takes a granularity",
            reference: "orders.ordered_at__month",
            expected_target: model("orders", "ordered_at", &[], Some(Granularity::Month)),
        },
        DimensionTestCase {
            description: "a bare name is a dimension of the metric's own model",
            reference: "channel",
            expected_target: model("orders", "channel", &[], None),
        },
        DimensionTestCase {
            description: "metric_time takes a granularity",
            reference: "metric_time__quarter",
            expected_target: Some(DimensionTarget::MetricTime {
                granularity: Some(Granularity::Quarter),
            }),
        },
        DimensionTestCase {
            description: "a categorical dimension takes no granularity",
            reference: "orders.channel__month",
            expected_target: None,
        },
        DimensionTestCase {
            description: "a bare name of another model's dimension names nothing",
            reference: "country",
            expected_target: None,
        },
    ];
    for test_case in test_cases {
        let target: Option<DimensionTarget> =
            resolve_dimension(&project, test_case.reference, &["orders"]).ok();
        assert_eq!(
            target, test_case.expected_target,
            "{}",
            test_case.description
        );
    }
}
