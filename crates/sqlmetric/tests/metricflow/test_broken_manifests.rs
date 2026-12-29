//! The shop manifest, broken one way at a time: each break fails loudly, and each left-out metric takes its readers with it.

use sqlmetric::diagnostics::types::DiagnosticCode;

use crate::helpers::{diagnostics, edited_manifest, edited_project, errors_of, missing_warnings};
use crate::test_types::{BrokenManifestTestCase, ManifestEdit, ManifestLoadFailureTestCase};

#[test]
fn given_a_broken_shop_manifest_when_compiling_then_it_reports_its_errors_and_warnings() {
    let test_cases = [
        BrokenManifestTestCase {
            description: "a simple metric of a measure no model defines",
            edits: &[ManifestEdit {
                from: "\"measure\": {\"name\": \"median_order_total\"",
                to: "\"measure\": {\"name\": \"median_order_totl\"",
            }],
            expected_errors: &[(
                DiagnosticCode::UnknownReference,
                "metric \"median_order_value\" reads measure \"median_order_totl\", which no semantic model defines",
            )],
            expected_warnings: &[],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a derived expression that is not SQL, and the saved query that lists it",
            edits: &[ManifestEdit {
                from: "\"expr\": \"(revenue - revenue_ly) / revenue_ly\"",
                to: "\"expr\": \"(revenue - revenue_ly) /\"",
            }],
            expected_errors: &[(
                DiagnosticCode::InvalidExpression,
                "metric \"revenue_yoy_growth\" expr",
            )],
            expected_warnings: &[
                "saved query \"sales\" is left out: it lists metric \"revenue_yoy_growth\", which is left out",
            ],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a measure with an aggregation sqlmetric does not know, and the metric that reads it",
            edits: &[ManifestEdit {
                from: "\"agg\": \"median\"",
                to: "\"agg\": \"mode\"",
            }],
            expected_errors: &[
                (
                    DiagnosticCode::InvalidMetric,
                    "metric \"orders.median_order_total\": unknown agg \"mode\"",
                ),
                (
                    DiagnosticCode::UnknownReference,
                    "metric \"median_order_value\"",
                ),
            ],
            expected_warnings: &[],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a rolling window of no periods",
            edits: &[ManifestEdit {
                from: "{\"count\": 28, \"granularity\": \"day\"}",
                to: "{\"count\": 0, \"granularity\": \"day\"}",
            }],
            expected_errors: &[(
                DiagnosticCode::InvalidMetric,
                "metric \"revenue_rolling_28d\" has a window of 0 day, which must be at least one period",
            )],
            expected_warnings: &[],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a metric whose time_granularity is a custom grain of the time spine is left out with its readers, not an error",
            edits: &[
                ManifestEdit {
                    from: "\"custom_granularities\": []}]}",
                    to: "\"custom_granularities\": [{\"name\": \"fiscal_quarter\", \"column_name\": \"fiscal_quarter\"}]}]}",
                },
                ManifestEdit {
                    from: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": null}",
                    to: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": \"fiscal_quarter\"}",
                },
            ],
            expected_errors: &[],
            expected_warnings: &[
                "metric \"revenue\" is left out: granularity \"fiscal_quarter\" is not a standard granularity, and custom granularities are not supported yet",
                "metric \"average_order_value\" is left out: it reads \"revenue\", which is left out",
            ],
            expected_left_out: &["revenue", "average_order_value"],
        },
        BrokenManifestTestCase {
            description: "a saved query grouped by a date part is left out, and the project still loads",
            edits: &[ManifestEdit {
                from: "\"group_by\": [\"TimeDimension('metric_time', 'month')\", \"Dimension('order__channel')\"]",
                to: "\"group_by\": [\"TimeDimension('metric_time', date_part_name='year')\", \"Dimension('order__channel')\"]",
            }],
            expected_errors: &[],
            expected_warnings: &[
                "saved query \"finance\" is left out: it groups by TimeDimension('metric_time', date_part_name='year'), a date part, which a semantic view does not take yet",
            ],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a misspelled time_granularity fails the project",
            edits: &[ManifestEdit {
                from: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": null}",
                to: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": \"mnth\"}",
            }],
            expected_errors: &[(
                DiagnosticCode::InvalidMetric,
                "metric \"revenue\" has unknown time_granularity \"mnth\"",
            )],
            expected_warnings: &[],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a time_granularity no time spine defines fails the project",
            edits: &[ManifestEdit {
                from: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": null}",
                to: "\"label\": \"revenue\", \"config\": {\"meta\": {}}, \"time_granularity\": \"fiscal_quarter\"}",
            }],
            expected_errors: &[(
                DiagnosticCode::InvalidMetric,
                "metric \"revenue\" has unknown time_granularity \"fiscal_quarter\"",
            )],
            expected_warnings: &[],
            expected_left_out: &[],
        },
        BrokenManifestTestCase {
            description: "a metric of a type sqlmetric does not know is left out with its readers, not an error",
            edits: &[ManifestEdit {
                from: "\"description\": \"Net order value, cancelled orders excluded\", \"type\": \"simple\"",
                to: "\"description\": \"Net order value, cancelled orders excluded\", \"type\": \"percentile\"",
            }],
            expected_errors: &[],
            expected_warnings: &[
                "metric \"revenue\" is left out: its type \"percentile\" is not a metric type sqlmetric knows",
                "metric \"average_order_value\" is left out: it reads \"revenue\", which is left out",
            ],
            expected_left_out: &["revenue", "average_order_value"],
        },
        BrokenManifestTestCase {
            description: "a derived metric of a metric left out for its filter is left out with it, not an error",
            edits: &[ManifestEdit {
                from: "\"type_params\": {\"measure\": {\"name\": \"item_revenue\", \"filter\": null",
                to: "\"type_params\": {\"measure\": {\"name\": \"item_revenue\", \"filter\": \
                     {\"where_filters\": [{\"where_sql_template\": \"{{ Dimension('order_line__product').limit(1) }} = 1\"}]}",
            }],
            expected_errors: &[],
            expected_warnings: &[
                "metric \"item_revenue\" is left out",
                "metric \"units_sold_by_category_share\" is left out: it reads \"item_revenue\", which is left out",
            ],
            expected_left_out: &[],
        },
    ];
    for test_case in test_cases {
        let edits: Vec<(&str, &str)> = test_case
            .edits
            .iter()
            .map(|edit| (edit.from, edit.to))
            .collect();
        let directory = edited_manifest(&edits);
        let found = diagnostics(directory.path());
        let listed: Vec<String> = edited_project(directory.path())
            .metrics
            .into_iter()
            .map(|metric| metric.name)
            .filter(|name| test_case.expected_left_out.contains(&name.as_str()))
            .collect();
        assert_eq!(
            listed,
            Vec::<String>::new(),
            "{}: the project lists a left-out metric",
            test_case.description
        );
        let errors = errors_of(&found);
        let codes: Vec<DiagnosticCode> = errors.iter().map(|(code, _)| *code).collect();
        assert_eq!(
            codes,
            test_case
                .expected_errors
                .iter()
                .map(|(code, _)| *code)
                .collect::<Vec<DiagnosticCode>>(),
            "{}: {found:#?}",
            test_case.description
        );
        let missing: Vec<&str> = errors
            .iter()
            .zip(test_case.expected_errors)
            .filter(|((_, message), (_, fragment))| !message.contains(fragment))
            .map(|(_, (_, fragment))| *fragment)
            .collect();
        assert_eq!(
            missing,
            Vec::<&str>::new(),
            "{}: {found:#?}",
            test_case.description
        );
        assert_eq!(
            missing_warnings(&found, test_case.expected_warnings),
            Vec::<&str>::new(),
            "{}: {found:#?}",
            test_case.description
        );
    }
}

#[test]
fn given_an_unreadable_manifest_when_loading_then_loading_stops_with_its_error() {
    let test_cases = [ManifestLoadFailureTestCase {
        description: "semantic models that are not a list",
        edit: ManifestEdit {
            from: "{\"semantic_models\": [{\"name\": \"orders\"",
            to: "{\"semantic_models\": {\"name\": \"orders\"",
        },
        expected_error: "semantic_manifest.json: invalid type: map, expected a sequence",
    }];
    for test_case in test_cases {
        let directory = edited_manifest(&[(test_case.edit.from, test_case.edit.to)]);
        let error: Option<String> =
            sqlmetric::load_manifest(&directory.path().join("semantic_manifest.json"))
                .err()
                .map(|error| error.to_string());
        assert!(
            error
                .as_deref()
                .is_some_and(|error| error.contains(test_case.expected_error)),
            "{}: {error:?}",
            test_case.description
        );
    }
}
