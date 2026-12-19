//! Manifests from the shop project and MetricFlow's own fixtures load and compile without errors.

use crate::helpers::{manifest, severity_counts};
use crate::test_types::FixtureTestCase;

#[test]
fn given_metricflow_manifests_when_compiling_then_each_lowers_without_errors() {
    let test_cases = [
        FixtureTestCase {
            description: "the shop project, warning about the conversion metric and ignored options",
            path: "projects/shop_metricflow/semantic_manifest.json",
            expected_counts: (10, 48, 3),
            expected_severities: (0, 4),
        },
        FixtureTestCase {
            description: "MetricFlow's simple manifest, warning about each unsupported metric",
            path: "manifests/metricflow/simple_manifest.json",
            expected_counts: (12, 172, 4),
            expected_severities: (0, 48),
        },
        FixtureTestCase {
            description: "MetricFlow's slowly changing dimensions",
            path: "manifests/metricflow/scd_manifest.json",
            expected_counts: (7, 11, 0),
            expected_severities: (0, 2),
        },
        FixtureTestCase {
            description: "MetricFlow's multi-hop joins",
            path: "manifests/metricflow/multi_hop_join_manifest.json",
            expected_counts: (5, 5, 0),
            expected_severities: (0, 2),
        },
        FixtureTestCase {
            description: "MetricFlow's ambiguous names",
            path: "manifests/metricflow/ambiguous_resolution_manifest.json",
            expected_counts: (2, 27, 0),
            expected_severities: (0, 7),
        },
        FixtureTestCase {
            description: "MetricFlow's derived metrics",
            path: "manifests/metricflow/derived_metrics_manifest.json",
            expected_counts: (1, 8, 0),
            expected_severities: (0, 2),
        },
    ];
    for test_case in test_cases {
        let loaded = manifest(test_case.path);
        let counts = (
            loaded.project.semantic_models.len(),
            loaded.project.metrics.len(),
            loaded.project.views.len(),
        );
        assert_eq!(
            counts, test_case.expected_counts,
            "{}",
            test_case.description
        );
        assert_eq!(
            severity_counts(&loaded),
            test_case.expected_severities,
            "{}",
            test_case.description
        );
    }
}
