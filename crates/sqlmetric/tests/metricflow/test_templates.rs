//! MetricFlow filter templates, written into the shop manifest, and the filters they lower to.

use crate::helpers::{edited_manifest, edited_project, metric};
use crate::test_types::TemplateTestCase;

#[test]
fn given_a_filter_template_when_lowering_then_it_names_the_dimension_metricflow_means() {
    let test_cases = [
        TemplateTestCase {
            description: "a time dimension takes its grain as the second argument",
            template: "{{ TimeDimension('order__ordered_at', 'month') }} >= '2024-01-01'",
            expected_filter: Some("order__ordered_at__month >= '2024-01-01'"),
        },
        TemplateTestCase {
            description: "a time dimension's entity path is its third argument, not its grain",
            template: "{{ TimeDimension('ordered_at', 'MONTH', ['order']) }} >= '2024-01-01'",
            expected_filter: Some("order__ordered_at__month >= '2024-01-01'"),
        },
        TemplateTestCase {
            description: "a dimension's entity path is its second argument, by keyword too",
            template: "{{ Dimension('region_name', entity_path=['customer', 'region']) }} = 'North'",
            expected_filter: Some("customer__region__region_name = 'North'"),
        },
        TemplateTestCase {
            description: "a grain set by method replaces the argument's, and a grain already in the name is not repeated",
            template: "{{ TimeDimension('metric_time__week', 'week') }} > {{ TimeDimension('metric_time').grain('day') }}",
            expected_filter: Some("metric_time__week > metric_time__day"),
        },
        TemplateTestCase {
            description: "a date part extracts from the time dimension by day, so a coarser time is refused rather than truncated",
            template: "{{ TimeDimension('order__ordered_at', date_part_name='year') }} = 2024",
            expected_filter: Some("EXTRACT(year FROM order__ordered_at__day) = 2024"),
        },
        TemplateTestCase {
            description: "the day of week is ISO, Monday 1, as MetricFlow renders it on DuckDB",
            template: "{{ TimeDimension('metric_time', 'day', date_part_name='DOW') }} = 1",
            expected_filter: Some("EXTRACT(isodow FROM metric_time__day) = 1"),
        },
        TemplateTestCase {
            description: "a date part of a name that already reads days keeps the name",
            template: "{{ TimeDimension('metric_time__day', date_part_name='month') }} = 12",
            expected_filter: Some("EXTRACT(month FROM metric_time__day) = 12"),
        },
        TemplateTestCase {
            description: "a date part of a name read by month is left out, since a month has no single day",
            template: "{{ TimeDimension('metric_time__month', date_part_name='dow') }} = 1",
            expected_filter: None,
        },
        TemplateTestCase {
            description: "a metric filter names the metric by its entity, the column MetricFlow joins",
            template: "{{ Metric('revenue', group_by=['customer']) }} > 100",
            expected_filter: Some("customer__revenue > 100"),
        },
        TemplateTestCase {
            description: "a metric grouped by two entities is not supported yet, so the metric is left out",
            template: "{{ Metric('revenue', group_by=['customer', 'order']) }} > 100",
            expected_filter: None,
        },
    ];
    for test_case in test_cases {
        let edited: String = format!("{{\"where_sql_template\": \"{}\"}}", test_case.template);
        let directory = edited_manifest(&[(
            "{\"where_sql_template\": \"{{ Dimension('order__channel') }} = 'web'\"}",
            &edited,
        )]);
        let project = edited_project(directory.path());
        let filter: Option<String> = project
            .metrics
            .iter()
            .any(|candidate| candidate.name == "web_revenue")
            .then(|| {
                metric(&project, None, "web_revenue")
                    .filters
                    .last()
                    .cloned()
                    .unwrap_or_default()
            });
        assert_eq!(
            filter.as_deref(),
            test_case.expected_filter,
            "{}",
            test_case.description
        );
    }
}
