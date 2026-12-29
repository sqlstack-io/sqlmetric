//! Which shop queries the planner writes SQL for, and why it refuses the others.

use sqlmetric::diagnostics::types::DiagnosticCode;
use sqlmetric::ir::models::OrderKey;
use sqlmetric::plan_query;
use sqlmetric::planner::models::MetricQuery;

use crate::helpers::{filtered, query, shop};
use crate::test_types::{PlanTestCase, SavedOrderTestCase};

#[test]
fn given_shop_queries_when_planning_then_each_returns_its_columns_or_its_errors() {
    let project = shop();
    let test_cases = [
        PlanTestCase {
            description: "metrics of two models over a two-hop dimension keep the query's column order",
            query: query(
                &["session_count", "order_count"],
                &["metric_time__quarter", "customer__region__region_name"],
                Some("2024-02-10"),
            ),
            expected_outcome: Ok(vec![
                "metric_time__quarter",
                "customer__region__region_name",
                "session_count",
                "order_count",
            ]),
        },
        PlanTestCase {
            description: "a customer metric grouped by the plan version valid at its default time",
            query: query(&["customer_count"], &["customer__plan_tier"], None),
            expected_outcome: Ok(vec!["customer__plan_tier", "customer_count"]),
        },
        PlanTestCase {
            description: "a query filter applies to every metric, so each must reach its dimension",
            query: filtered(
                query(&["revenue", "session_count"], &["metric_time__year"], None),
                &["store__store_format = 'outlet'"],
            ),
            expected_outcome: Err(vec![DiagnosticCode::NoJoinPath]),
        },
        PlanTestCase {
            description: "a bare name in a query filter must be a dimension of every metric's model",
            query: filtered(
                query(&["revenue", "session_count"], &["metric_time__year"], None),
                &["status = 'completed'"],
            ),
            expected_outcome: Err(vec![DiagnosticCode::UnknownReference]),
        },
        PlanTestCase {
            description: "an unknown metric and a metric named twice are both reported",
            query: query(&["revenue", "revenue", "bookings"], &[], None),
            expected_outcome: Err(vec![
                DiagnosticCode::DuplicateName,
                DiagnosticCode::UnknownReference,
            ]),
        },
        PlanTestCase {
            description: "an expression over expressions of two models' metrics",
            query: query(
                &["refund_rate", "net_revenue"],
                &["metric_time__month"],
                None,
            ),
            expected_outcome: Ok(vec!["metric_time__month", "refund_rate", "net_revenue"]),
        },
        PlanTestCase {
            description: "year to date and an offset growth read through the time spine",
            query: query(
                &["revenue_ytd", "revenue_yoy_growth"],
                &["metric_time__month"],
                None,
            ),
            expected_outcome: Ok(vec![
                "metric_time__month",
                "revenue_ytd",
                "revenue_yoy_growth",
            ]),
        },
        PlanTestCase {
            description: "a cumulative window without metric_time, which MetricFlow refuses too",
            query: query(&["revenue_ytd"], &["order__channel"], None),
            expected_outcome: Err(vec![DiagnosticCode::Unsupported]),
        },
        PlanTestCase {
            description: "a dimension the metric's model cannot reach",
            query: query(&["session_count"], &["store__store_format"], None),
            expected_outcome: Err(vec![DiagnosticCode::NoJoinPath]),
        },
        PlanTestCase {
            description: "metric time finer than the metric's own day",
            query: query(&["revenue"], &["metric_time__hour"], None),
            expected_outcome: Err(vec![DiagnosticCode::InvalidTime]),
        },
        PlanTestCase {
            description: "a start time that is no date",
            query: query(&["revenue"], &["metric_time__day"], Some("last week")),
            expected_outcome: Err(vec![DiagnosticCode::InvalidTime]),
        },
    ];
    for test_case in test_cases {
        let planned: Result<Vec<String>, Vec<DiagnosticCode>> =
            plan_query(&project, &test_case.query)
                .map(|planned| planned.columns)
                .map_err(|diagnostics| {
                    diagnostics
                        .iter()
                        .map(|diagnostic| diagnostic.code)
                        .collect()
                });
        assert_eq!(
            planned,
            test_case
                .expected_outcome
                .map(|columns| columns.iter().map(|column| (*column).to_owned()).collect()),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_whole_saved_query_when_a_query_sets_only_its_order_or_only_its_limit_then_the_plan_keeps_the_saved_other()
 {
    let project = shop();
    let revenue = |descending: bool| OrderKey {
        name: "revenue".to_owned(),
        descending,
    };
    let test_cases = [
        SavedOrderTestCase {
            description: "neither set: the saved order and limit",
            order_by: Vec::new(),
            limit: None,
            expected_ending: "ORDER BY \"revenue\" DESC, \"metric_time__month\", \"order__channel\"\nLIMIT 3",
        },
        SavedOrderTestCase {
            description: "only the limit set: the saved order with the new limit",
            order_by: Vec::new(),
            limit: Some(5),
            expected_ending: "ORDER BY \"revenue\" DESC, \"metric_time__month\", \"order__channel\"\nLIMIT 5",
        },
        SavedOrderTestCase {
            description: "only the order set: the new order with the saved limit",
            order_by: vec![revenue(false)],
            limit: None,
            expected_ending: "ORDER BY \"revenue\", \"metric_time__month\", \"order__channel\"\nLIMIT 3",
        },
    ];
    for test_case in test_cases {
        let request = MetricQuery {
            view: Some("top_channel_months".to_owned()),
            order_by: test_case.order_by,
            limit: test_case.limit,
            ..query(&[], &[], None)
        };
        let planned = plan_query(&project, &request)
            .unwrap_or_else(|errors| panic!("{}: {errors:?}", test_case.description));
        assert!(
            planned.sql.ends_with(test_case.expected_ending),
            "{}: {}",
            test_case.description,
            planned.sql
        );
    }
}
