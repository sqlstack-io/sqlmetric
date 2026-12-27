//! The metric each view's `COUNT(*)` reads: its one count of its own model's rows.

use sqlmetric::ir::models::SemanticProject;
use sqlmetric::ir::types::Aggregation;

use crate::helpers::{shop, with_metric};
use crate::test_types::{AddedMetric, RowCountTestCase};

#[test]
fn given_a_view_when_finding_its_row_count_then_its_one_count_of_its_models_rows_is_read() {
    let test_cases = [
        RowCountTestCase {
            description: "a filtered count_distinct of the primary key",
            view: "sales",
            added: None,
            expected_metric: Ok("orders.order_count"),
        },
        RowCountTestCase {
            description: "a sum of 1 on a model of a composite key",
            view: "merchandising",
            added: None,
            expected_metric: Ok("order_items.line_count"),
        },
        RowCountTestCase {
            description: "a count of a constant",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "refund_rows",
                agg: Aggregation::Count,
                expr: "'x'",
            }),
            expected_metric: Ok("refunds.refund_rows"),
        },
        RowCountTestCase {
            description: "a count of texts joined with a column is NULL where the column is",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "reasons",
                agg: Aggregation::Count,
                expr: "'#' || reason || '#'",
            }),
            expected_metric: Err(
                "semantic view \"finance\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view a metric counting the rows of model \"orders\", such as order_count with agg count over order_id, or one with agg sum over 1",
            ),
        },
        RowCountTestCase {
            description: "a count of a float's text reads a column of that name",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "infinite",
                agg: Aggregation::Count,
                expr: "inf",
            }),
            expected_metric: Err(
                "semantic view \"finance\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view a metric counting the rows of model \"orders\", such as order_count with agg count over order_id, or one with agg sum over 1",
            ),
        },
        RowCountTestCase {
            description: "a count_distinct of a constant counts one, not the rows",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "one",
                agg: Aggregation::CountDistinct,
                expr: "1",
            }),
            expected_metric: Err(
                "semantic view \"finance\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view a metric counting the rows of model \"orders\", such as order_count with agg count over order_id, or one with agg sum over 1",
            ),
        },
        RowCountTestCase {
            description: "a sum of 2 counts each row twice",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "twice",
                agg: Aggregation::Sum,
                expr: "2",
            }),
            expected_metric: Err(
                "semantic view \"finance\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view a metric counting the rows of model \"orders\", such as order_count with agg count over order_id, or one with agg sum over 1",
            ),
        },
        RowCountTestCase {
            description: "a count of a foreign key skips rows without one",
            view: "finance",
            added: Some(AddedMetric {
                model: "refunds",
                name: "refunded_orders",
                agg: Aggregation::Count,
                expr: "order_id",
            }),
            expected_metric: Err(
                "semantic view \"finance\" has no metric that counts its rows, so it cannot answer COUNT(*); add to the view a metric counting the rows of model \"orders\", such as order_count with agg count over order_id, or one with agg sum over 1",
            ),
        },
        RowCountTestCase {
            description: "a sum of 1 beside the filtered key count counts other rows, so both are named",
            view: "sales",
            added: Some(AddedMetric {
                model: "orders",
                name: "order_rows",
                agg: Aggregation::Sum,
                expr: "1",
            }),
            expected_metric: Err(
                "semantic view \"sales\" has several metrics that count rows, so COUNT(*) is ambiguous; select one of SUM(\"orders.order_count\"), SUM(\"orders.order_rows\")",
            ),
        },
    ];
    for test_case in test_cases {
        let project: SemanticProject = test_case
            .added
            .as_ref()
            .map_or_else(shop, |added| with_metric(test_case.view, added));
        let view = project
            .views
            .iter()
            .find(|view| view.name == test_case.view)
            .expect("the view");
        assert_eq!(
            sqlmetric::row_count_metric(&project, view),
            test_case
                .expected_metric
                .map(str::to_owned)
                .map_err(str::to_owned),
            "{}",
            test_case.description
        );
    }
}
