//! `sqlmetric compile`: the summary, the diagnostics and the exit codes.

use crate::helpers::{diagnostic_field, edited, mismatched, project, sqlmetric, without};
use crate::test_types::{
    ExactRunTestCase, FragmentRunTestCase, JsonReportTestCase, ProjectSource, ShopEdit,
};

const ROLE_BREAK: ShopEdit = ShopEdit {
    file: "semantic/views.toml",
    from: "\"ship_to__country\"",
    to: "\"addresses.country\"",
};

#[test]
fn given_shop_projects_when_compiling_then_output_and_exit_code_match_exactly() {
    let test_cases = [
        ExactRunTestCase {
            description: "a valid project prints its summary and exits 0",
            source: ProjectSource::default(),
            arguments: &["compile"],
            expected_code: 0,
            expected_stdout: "Compiled 11 semantic models, 41 metrics and 5 views: 0 errors and 0 warnings.\n",
            expected_stderr: "",
        },
        ExactRunTestCase {
            description: "a compiled query prints the planner's DuckDB SQL as it is, with no semicolon added",
            source: ProjectSource::default(),
            arguments: &["compile", "--metrics", "revenue_total"],
            expected_code: 0,
            expected_stdout: "WITH b0_rows AS (\nSELECT t0.c0 AS \"__value\"\n\
                FROM (SELECT net_amount AS c0, status AS c1 FROM marts.fct_orders) AS t0\n\
                WHERE ((t0.c1) <> 'cancelled'\n) AND ((t0.c1) <> 'cancelled'\n)\n),\nb0 AS (\n\
                SELECT SUM(r.\"__value\") AS \"b0\", TRUE AS \"b0__present\"\nFROM b0_rows AS r\n)\n\
                SELECT \"b0\" AS \"revenue_total\"\nFROM (\nSELECT b0.\"b0\", b0.\"b0__present\"\nFROM b0\n\
                ) AS joined\n",
            expected_stderr: "",
        },
        ExactRunTestCase {
            description: "an ambiguous role names each join path, suggests one and exits 1",
            source: edited(ROLE_BREAK),
            arguments: &["compile"],
            expected_code: 1,
            expected_stdout: "Failed to compile 11 semantic models, 41 metrics and 5 views: 1 error and 0 warnings.\n",
            expected_stderr: "error[SM007]: view \"sales\" dimension: \"addresses.country\" is reachable from model \"orders\" by 2 \
                 join paths: orders -bill_to-> addresses; orders -ship_to-> addresses; name the path with its entities, \
                 such as \"bill_to__country\"\n  --> semantic/views.toml (semantic_view.sales)\n",
        },
        ExactRunTestCase {
            description: "a query whose only metric drops its group-by has no groups to report, so it is refused",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--metrics",
                "revenue_total",
                "--group-by",
                "orders.channel",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: every metric of the query changes its grain to drop a group-by, so no \
                 metric gives the query's groups; add a metric at the query's grain\n",
        },
        ExactRunTestCase {
            description: "the start of a month is refused by year, which is not supported yet",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--metrics",
                "inventory.stock_at_month_start",
                "--group-by",
                "metric_time__year",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: metric \"inventory.units_on_hand\": a start of a period finer than \
                 the query's grain is not supported yet; group by metric time at that grain or finer\n",
        },
        ExactRunTestCase {
            description: "the start of a month of a semi-additive metric is refused by week, where each week reads one day",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--metrics",
                "inventory.stock_at_month_start",
                "--group-by",
                "metric_time__week",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: metric \"inventory.units_on_hand\": a cumulative window, a fill, an \
                 offset finer than the query's grain or a start of a period by week of a semi-additive metric \
                 is not supported yet\n",
        },
        ExactRunTestCase {
            description: "a metric filter in a view's query is refused, since the metric's own rows would bypass the view's rules",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--view",
                "sales",
                "--where",
                "customer__orders.order_count >= 3",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: metric \"orders.revenue\": \"customer__orders.order_count\" filters by a metric, \
                 which is not supported yet in a semantic view's query or inside another metric filter\n\
                 error[SM012]: metric \"orders.order_count\": \"customer__orders.order_count\" filters by a metric, \
                 which is not supported yet in a semantic view's query or inside another metric filter\n",
        },
        ExactRunTestCase {
            description: "a metric filtering by itself is refused rather than planned without end",
            source: edited(ShopEdit {
                file: "semantic/sales.toml",
                from: "average_order_value = {",
                to: "loop_revenue = { agg = \"sum\", expr = \"net_amount\", filter = \"customer__orders.loop_revenue > 0\" }\n\
                     average_order_value = {",
            }),
            arguments: &["compile", "--metrics", "orders.loop_revenue"],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM010]: metric \"orders.loop_revenue\": \"customer__orders.loop_revenue\" filters by a metric \
                 that cannot be computed: metric \"orders.loop_revenue\": \"customer__orders.loop_revenue\" filters by a \
                 metric, which is not supported yet in a semantic view's query or inside another metric filter\n",
        },
        ExactRunTestCase {
            description: "a name that is both a dimension and a metric per entity is refused, not read as either",
            source: edited(ShopEdit {
                file: "semantic/customers.toml",
                from: "is_employee = {}",
                to: "is_employee = {}\nrevenue_total = { expr = \"1\" }",
            }),
            arguments: &[
                "compile",
                "--metrics",
                "orders.order_count",
                "--where",
                "customer__revenue_total > 0",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM001]: metric \"orders.order_count\": \"customer__revenue_total\" names both a dimension \
                 and a metric per entity; rename one of them\n",
        },
        ExactRunTestCase {
            description: "a conversion in a view with a default filter is refused, which would filter only its base rows",
            source: edited(ShopEdit {
                file: "semantic/views.toml",
                from: "[semantic_view.regional_sales]",
                to: "[semantic_view.mobile_conversion]\nmetrics = [\"session_to_order_conversion\"]\n\
                     dimensions = [\"metric_time\"]\ndefault_filters = [\"sessions.device = 'mobile'\"]\n\n\
                     [semantic_view.regional_sales]",
            }),
            arguments: &[
                "compile",
                "--view",
                "mobile_conversion",
                "--metrics",
                "session_to_order_conversion",
                "--group-by",
                "metric_time__month",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: metric \"session_to_order_conversion\" is a conversion inside a semantic view \
                 with default filters or rls rules, which the query planner does not support yet\n  \
                 --> semantic/metrics.toml (metric.session_to_order_conversion)\n",
        },
        ExactRunTestCase {
            description: "a conversion's constant property must name a dimension or entity of each side",
            source: edited(ShopEdit {
                file: "semantic/metrics.toml",
                from: "entity = \"customer\", calculation = \"count\" }",
                to: "entity = \"customer\", calculation = \"count\", \
                     constant_properties = [{ base = \"device\", converted = \"colour\" }] }",
            }),
            arguments: &["compile"],
            expected_code: 1,
            expected_stdout: "Failed to compile 11 semantic models, 41 metrics and 5 views: 1 error and 0 warnings.\n",
            expected_stderr: "error[SM002]: metric \"customers_converting\" keeps constant property \"colour\", which \
                 model \"orders\" has no dimension or entity for\n  --> semantic/metrics.toml (metric.customers_converting)\n",
        },
        ExactRunTestCase {
            description: "a view whose metrics share a model refuses an entity it does not offer",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--view",
                "merchandising",
                "--metrics",
                "order_items.units_sold",
                "--group-by",
                "order_line",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM002]: view \"merchandising\" does not offer dimension \"order_line\"; it offers \
                 metric_time, products.category, products.brand\n  --> semantic/views.toml (semantic_view.merchandising)\n",
        },
        ExactRunTestCase {
            description: "a group-by of one part of a composite key is refused, naming the whole key",
            source: ProjectSource::default(),
            arguments: &[
                "compile",
                "--metrics",
                "order_items.units_sold",
                "--group-by",
                "order_line__line_number",
            ],
            expected_code: 4,
            expected_stdout: "",
            expected_stderr: "error[SM012]: \"order_line__line_number\" groups by one part of entity \
                 \"order_line\"'s composite key [order_id, line_number]; group by \"order_line\" for every part\n",
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let (code, stdout, stderr) = sqlmetric(directory.path(), test_case.arguments);
        assert_eq!(code, test_case.expected_code, "{}", test_case.description);
        assert_eq!(
            stdout, test_case.expected_stdout,
            "{}",
            test_case.description
        );
        assert_eq!(
            stderr, test_case.expected_stderr,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_shop_projects_when_compiling_to_json_then_the_report_lists_each_diagnostic() {
    let test_cases = [
        JsonReportTestCase {
            description: "a valid project reports ok and no diagnostics",
            source: ProjectSource::default(),
            expected_code: 0,
            expected_ok: true,
            expected_codes: Vec::new(),
            expected_files: Vec::new(),
        },
        JsonReportTestCase {
            description: "an ambiguous role reports SM007 in the views file",
            source: edited(ROLE_BREAK),
            expected_code: 1,
            expected_ok: false,
            expected_codes: vec!["SM007"],
            expected_files: vec!["semantic/views.toml"],
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let (code, stdout, _) = sqlmetric(directory.path(), &["compile", "--json"]);
        assert_eq!(code, test_case.expected_code, "{}", test_case.description);
        let report: serde_json::Value = serde_json::from_str(&stdout).expect("JSON");
        assert_eq!(
            report["ok"], test_case.expected_ok,
            "{}",
            test_case.description
        );
        assert_eq!(
            diagnostic_field(&report, &["code"]),
            test_case.expected_codes,
            "{}",
            test_case.description
        );
        assert_eq!(
            diagnostic_field(&report, &["origin", "file"]),
            test_case.expected_files,
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_a_bad_name_project_or_flag_when_running_then_each_exits_with_its_own_code() {
    let test_cases = [
        FragmentRunTestCase {
            description: "a schema name that names nothing exits 3",
            source: ProjectSource::default(),
            arguments: &["schema", "nothing_here"],
            expected_code: 3,
            expected_stdout_prefix: "",
            expected_stdout_suffix: "",
            expected_present: vec!["\"nothing_here\" names no view, metric or semantic model"],
            expected_absent: Vec::new(),
        },
        FragmentRunTestCase {
            description: "a directory without a project file exits 2",
            source: without("sqlmetric.toml"),
            arguments: &["compile"],
            expected_code: 2,
            expected_stdout_prefix: "",
            expected_stdout_suffix: "",
            expected_present: vec!["has no sqlmetric.toml"],
            expected_absent: Vec::new(),
        },
        FragmentRunTestCase {
            description: "an unknown flag is a usage error, exiting 64 rather than a load failure's 2",
            source: ProjectSource::default(),
            arguments: &["compile", "--bogus"],
            expected_code: 64,
            expected_stdout_prefix: "",
            expected_stdout_suffix: "",
            expected_present: vec!["unexpected argument '--bogus'"],
            expected_absent: Vec::new(),
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let (code, _, stderr) = sqlmetric(directory.path(), test_case.arguments);
        assert_eq!(code, test_case.expected_code, "{}", test_case.description);
        assert_eq!(
            mismatched(&stderr, &test_case.expected_present, true),
            Vec::<String>::new(),
            "{}: {stderr}",
            test_case.description
        );
    }
}
