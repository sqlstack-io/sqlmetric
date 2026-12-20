//! `sqlmetric schema`: the catalog and one view or metric in full.

use crate::helpers::{mismatched, project, shop_root, sqlmetric};
use crate::test_types::{FragmentRunTestCase, MetricJsonTestCase, ProjectSource};

#[test]
fn given_the_shop_project_when_running_schema_then_the_text_shows_each_part() {
    let test_cases = [
        FragmentRunTestCase {
            description: "the catalog lists views first, with visible metrics only",
            source: ProjectSource::default(),
            arguments: &["schema"],
            expected_code: 0,
            expected_stdout_prefix: "Views\n  finance         4 metrics, 2 dimensions  Revenue after refunds\n",
            expected_stdout_suffix: "",
            expected_present: vec![
                "\n  web_funnel      3 metrics, 1 dimension\n",
                "\n  orders.revenue_last_year            revenue, -1 year\n",
                "\n  session_to_order_conversion         conversion rate from sessions.session_count to \
                 orders.customers_ordering by customer within 7 days\n",
            ],
            expected_absent: vec!["revenue_all_channels  "],
        },
        FragmentRunTestCase {
            description: "a view lists its dimensions, their models and its default filters",
            source: ProjectSource::default(),
            arguments: &["schema", "sales"],
            expected_code: 0,
            expected_stdout_prefix: "",
            expected_stdout_suffix: "\n  default filters  customers.is_employee = false\n",
            expected_present: vec![
                "\n    customer__plan_tier            categorical from customer_plans  free, plus or pro",
                "\n    ship_to__country               categorical from addresses\n",
            ],
            expected_absent: Vec::new(),
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let (code, stdout, _) = sqlmetric(directory.path(), test_case.arguments);
        assert_eq!(code, test_case.expected_code, "{}", test_case.description);
        assert!(
            stdout.starts_with(test_case.expected_stdout_prefix),
            "{}: {stdout}",
            test_case.description
        );
        assert!(
            stdout.ends_with(test_case.expected_stdout_suffix),
            "{}: {stdout}",
            test_case.description
        );
        assert_eq!(
            mismatched(&stdout, &test_case.expected_present, true),
            Vec::<String>::new(),
            "{}: {stdout}",
            test_case.description
        );
        assert_eq!(
            mismatched(&stdout, &test_case.expected_absent, false),
            Vec::<String>::new(),
            "{}: {stdout}",
            test_case.description
        );
    }
}

#[test]
fn given_a_metric_when_running_schema_json_then_it_names_its_inputs_and_models() {
    let test_cases = [MetricJsonTestCase {
        description: "a share of total reads revenue and its all-channel denominator",
        metric: "channel_share",
        expected_kind: "metric",
        expected_inputs: vec!["orders.revenue", "revenue_all_channels"],
        expected_models: vec!["orders"],
    }];
    for test_case in test_cases {
        let (code, stdout, _) = sqlmetric(&shop_root(), &["schema", test_case.metric, "--json"]);
        assert_eq!(code, 0, "{}", test_case.description);
        let details: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
        assert_eq!(
            details[0]["kind"], test_case.expected_kind,
            "{}",
            test_case.description
        );
        assert_eq!(
            details[0]["inputs"],
            serde_json::json!(test_case.expected_inputs),
            "{}",
            test_case.description
        );
        assert_eq!(
            details[0]["models"],
            serde_json::json!(test_case.expected_models),
            "{}",
            test_case.description
        );
    }
}
