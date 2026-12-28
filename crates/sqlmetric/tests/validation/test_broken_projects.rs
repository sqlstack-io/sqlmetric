//! The shop project, broken one way at a time: each break fails loudly, with only its diagnostics.

use sqlmetric::diagnostics::types::{DiagnosticCode, Severity};

use crate::helpers::{diagnostics, edited, edited_shop, missing_fragments, project, without};
use crate::test_types::{BreakTestCase, LoadFailureTestCase, ShopEdit};

#[test]
fn given_a_broken_shop_when_validating_then_it_reports_exactly_its_diagnostics() {
    let test_cases = [
        BreakTestCase {
            description: "an rls rule that reads no dimension restricts no rows",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "rls = [\"customer__region__region_name = @@CTX:region\"]",
                to: "rls = [\"@@CTX:region\"]",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidExpression,
                "view \"regional_sales\" rls rule \"@@CTX:region\" reads no dimension, so it does not restrict rows",
            )],
        },
        BreakTestCase {
            description: "a view dimension two join paths reach",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "\"stores.store_format\",\n]",
                to: "\"stores.store_format\",\n  \"regions.region_name\",\n]",
            },
            expected_diagnostics: &[(
                DiagnosticCode::AmbiguousJoinPath,
                "view \"sales\" dimension: \"regions.region_name\" is reachable from model \"orders\" by 2 join paths: \
                 orders -customer-> customers -region-> regions; orders -store-> stores -region-> regions; \
                 name the path with its entities, such as \"customer__region__region_name\"",
            )],
        },
        BreakTestCase {
            description: "a dimension of a model joined in two roles, read without naming the role",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "\"ship_to__country\"",
                to: "\"addresses.country\"",
            },
            expected_diagnostics: &[(
                DiagnosticCode::AmbiguousJoinPath,
                "orders -bill_to-> addresses; orders -ship_to-> addresses",
            )],
        },
        BreakTestCase {
            description: "a view dimension no join path reaches",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "dimensions = [\"metric_time\"]\n",
                to: "dimensions = [\"metric_time\", \"products.category\"]\n",
            },
            expected_diagnostics: &[
                (
                    DiagnosticCode::NoJoinPath,
                    "no join path from model \"orders\" to model \"products\"",
                ),
                (
                    DiagnosticCode::NoJoinPath,
                    "no join path from model \"sessions\" to model \"products\"",
                ),
            ],
        },
        BreakTestCase {
            description: "an entity path that starts at an entity the metric's model lacks",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "dimensions = [\"metric_time\", \"orders.channel\"]",
                to: "dimensions = [\"metric_time\", \"orders.channel\", \"customer__region__region_name\"]",
            },
            expected_diagnostics: &[(
                DiagnosticCode::NoJoinPath,
                "\"customer__region__region_name\" starts at entity \"customer\", which model \"refunds\" does not join on",
            )],
        },
        BreakTestCase {
            description: "a misspelled metric input",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "average_order_value = { expr = \"revenue / order_count\" }",
                to: "average_order_value = { expr = \"revenue / order_cuont\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::UnknownReference,
                "metric \"orders.average_order_value\" reads \"order_cuont\"",
            )],
        },
        BreakTestCase {
            description: "a base metric reading an undeclared column",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "expr = \"shipping_amount\"",
                to: "expr = \"shiping_amount\"",
            },
            expected_diagnostics: &[(
                DiagnosticCode::UnknownColumn,
                "reads \"shiping_amount\", which is not a column of marts.fct_orders (orders)",
            )],
        },
        BreakTestCase {
            description: "a dimension expression that is not SQL",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "is_discounted = { expr = \"discount_amount > 0\" }",
                to: "is_discounted = { expr = \"discount_amount >\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidExpression,
                "dimension \"is_discounted\" \"discount_amount >\" is not valid SQL",
            )],
        },
        BreakTestCase {
            description: "two metrics reading each other",
            edit: ShopEdit {
                file: "semantic/metrics.toml",
                from: "[metric.refund_rate]\nexpr = \"refunds.refunded_amount / orders.revenue\"",
                to: "[metric.refund_rate]\nexpr = \"refunds.refunded_amount / orders.revenue + loop_back\"\n\n[metric.loop_back]\nexpr = \"refund_rate * 0\"",
            },
            expected_diagnostics: &[
                (
                    DiagnosticCode::MetricCycle,
                    "metric \"loop_back\" depends on itself: loop_back -> refund_rate -> loop_back",
                ),
                (
                    DiagnosticCode::MetricCycle,
                    "metric \"refund_rate\" depends on itself: refund_rate -> loop_back -> refund_rate",
                ),
            ],
        },
        BreakTestCase {
            description: "time shifts without a time spine",
            edit: ShopEdit {
                file: "sqlmetric.toml",
                from: "time_spine = { relation = \"marts.dim_dates\", column = \"date_day\", granularity = \"day\" }",
                to: "",
            },
            expected_diagnostics: &[
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"orders.revenue_at_month_start\" shifts time",
                ),
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"orders.revenue_last_year\" shifts time",
                ),
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"orders.revenue_rolling_28d\" shifts time",
                ),
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"orders.revenue_to_date\" shifts time",
                ),
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"orders.revenue_ytd\" shifts time",
                ),
                (
                    DiagnosticCode::MissingTimeSpine,
                    "metric \"inventory.stock_at_month_start\" shifts time",
                ),
            ],
        },
        BreakTestCase {
            description: "a natural entity on a model without a validity window",
            edit: ShopEdit {
                file: "semantic/customers.toml",
                from: "validity = { start = \"valid_from\", end = \"valid_to\" }\n",
                to: "",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidEntity,
                "natural entity \"customer\" needs the model's validity window",
            )],
        },
        BreakTestCase {
            description: "a foreign key with fewer columns than the key it joins",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "order = { type = \"foreign\", expr = \"order_id\" }\nproduct",
                to: "order = { type = \"foreign\", expr = [\"order_id\", \"line_number\"] }\nproduct",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidEntity,
                "entity \"order\" has 2 key columns, but \"order\" in model \"orders\" has 1",
            )],
        },
        BreakTestCase {
            description: "a base metric with a time shift",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "refund_count = { agg = \"count\", expr = \"refund_id\" }",
                to: "refund_count = { agg = \"count\", expr = \"refund_id\", time_shift = \"-1 month\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidMetric,
                "a base metric (agg = ...) cannot change grain or time",
            )],
        },
        BreakTestCase {
            description: "a metric's default grain that names no granularity",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "refund_count = { agg = \"count\", expr = \"refund_id\" }",
                to: "refund_count = { agg = \"count\", expr = \"refund_id\", time_granularity = \"fortnight\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidMetric,
                "metric \"refund_count\": unknown time_granularity \"fortnight\"",
            )],
        },
        BreakTestCase {
            description: "a default grain finer than the time a metric aggregates over",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "refund_count = { agg = \"count\", expr = \"refund_id\" }",
                to: "refund_count = { agg = \"count\", expr = \"refund_id\", time_granularity = \"hour\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidMetric,
                "metric \"refunds.refund_count\": time_granularity \"hour\" is finer than \"day\", the grain of the time it aggregates over",
            )],
        },
        BreakTestCase {
            description: "an include grain that does not say how to aggregate back",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "grain = { include = [\"metric_time__day\"], agg = \"average\" }",
                to: "grain = { include = [\"metric_time__day\"] }",
            },
            expected_diagnostics: &[
                (DiagnosticCode::InvalidMetric, "grain include needs agg"),
                (
                    DiagnosticCode::UnknownReference,
                    "view \"sales\" lists metric \"orders.average_daily_revenue\", which does not exist",
                ),
            ],
        },
        BreakTestCase {
            description: "a metric filter on a misspelled dimension",
            edit: ShopEdit {
                file: "semantic/metrics.toml",
                from: "filter = \"orders.channel = 'web'\"",
                to: "filter = \"orders.chanel = 'web'\"",
            },
            expected_diagnostics: &[(
                DiagnosticCode::UnknownReference,
                "metric \"web_revenue\" filter \"orders.chanel = 'web'\": \"orders.chanel\": model \"orders\" has no dimension or entity \"chanel\"",
            )],
        },
        BreakTestCase {
            description: "a project metric defined in two files",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "[semantic_view.sales]",
                to: "[metric.net_revenue]\nexpr = \"orders.revenue\"\n\n[semantic_view.sales]",
            },
            expected_diagnostics: &[(
                DiagnosticCode::DuplicateName,
                "metric \"net_revenue\" is defined twice; first in semantic/metrics.toml (metric.net_revenue)",
            )],
        },
        BreakTestCase {
            description: "a second model keyed one to one by customer makes no diamond",
            edit: ShopEdit {
                file: "semantic/customers.toml",
                from: "[semantic_model.addresses]\n",
                to: "[semantic_model.customer_scores]\nrelation = \"marts.dim_customer_scores\"\n\n[semantic_model.customer_scores.columns]\ncustomer_id = \"BIGINT\"\nscore = \"INTEGER\"\n\n[semantic_model.customer_scores.entities]\ncustomer = { type = \"primary\", expr = \"customer_id\" }\n\n[semantic_model.customer_scores.dimensions]\nscore = {}\n\n[semantic_model.addresses]\n",
            },
            expected_diagnostics: &[],
        },
        BreakTestCase {
            description: "a dimension of a slowly changing model joins from its facts only, not through customers",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "  \"ship_to__country\",\n",
                to: "  \"ship_to__country\",\n  \"customer_plans.plan_tier\",\n",
            },
            expected_diagnostics: &[],
        },
        BreakTestCase {
            description: "a unique key beside the primary key leaves a role's arity alone",
            edit: ShopEdit {
                file: "semantic/customers.toml",
                from: "address = { type = \"primary\", expr = \"address_id\" }\n",
                to: "address = { type = \"primary\", expr = \"address_id\" }\naddr_code = { type = \"unique\", expr = [\"country\", \"postcode_area\"] }\n",
            },
            expected_diagnostics: &[],
        },
        BreakTestCase {
            description: "an entity path whose second hop the first model does not join on",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "  \"customer__plan_tier\",\n",
                to: "  \"customer__plan_tier\",\n  \"store__customer__plan_tier\",\n",
            },
            expected_diagnostics: &[(
                DiagnosticCode::NoJoinPath,
                "\"store__customer__plan_tier\" joins on entity \"customer\" from model \"stores\", which do not join on it",
            )],
        },
        BreakTestCase {
            description: "a dimension expression with a FROM clause",
            edit: ShopEdit {
                file: "semantic/sales.toml",
                from: "channel = { description = \"web or store\" }",
                to: "channel = { expr = \"channel FROM marts.secret_table\", description = \"web or store\" }",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidExpression,
                "without an alias, FROM, WHERE or other clause",
            )],
        },
        BreakTestCase {
            description: "a time shift of a metric with no time, beside a metric of the same model with one",
            edit: ShopEdit {
                file: "semantic/stores.toml",
                from: "opened_at = { type = \"time\", granularity = \"day\" }\n",
                to: "opened_at = { type = \"time\", granularity = \"day\" }\n\n[semantic_model.stores.metrics]\nstore_count = { agg = \"count\", expr = \"store_id\" }\nstores_opened = { agg = \"count\", expr = \"store_id\", time_dimension = \"opened_at\" }\nstore_count_last_year = { metric = \"store_count\", time_shift = \"-1 year\" }\n",
            },
            expected_diagnostics: &[(
                DiagnosticCode::InvalidTime,
                "shifts time, but metric \"stores.store_count\" has no time_dimension",
            )],
        },
        BreakTestCase {
            description: "granularities finer than the time spine and the dimension",
            edit: ShopEdit {
                file: "semantic/views.toml",
                from: "  \"metric_time\",\n  \"orders.channel\",\n  \"orders.status\",\n",
                to: "  \"metric_time__second\",\n  \"orders.ordered_at__hour\",\n  \"orders.status\",\n",
            },
            expected_diagnostics: &[
                (
                    DiagnosticCode::InvalidTime,
                    "\"metric_time__second\" asks for second, but the time spine is only as fine as day",
                ),
                (
                    DiagnosticCode::InvalidTime,
                    "\"orders.ordered_at__hour\" asks for hour, but \"orders.ordered_at\" is only as fine as day",
                ),
            ],
        },
        BreakTestCase {
            description: "a customer metric without a default time dimension cannot pick one of a customer's plan versions",
            edit: ShopEdit {
                file: "semantic/customers.toml",
                from: "default_time_dimension = \"signed_up_at\"\n\n[semantic_model.customers.columns]\ncustomer_id = \"BIGINT\"\nregion_id = \"BIGINT\"\nsigned_up_at = \"TIMESTAMP\"\nacquisition_channel = \"VARCHAR\"\nis_employee = \"BOOLEAN\"\n\n[semantic_model.customers.entities]\ncustomer = { type = \"primary\", expr = \"customer_id\" }\nregion = { type = \"foreign\", expr = \"region_id\" }\n\n[semantic_model.customers.dimensions]\nsigned_up_at = { type = \"time\", granularity = \"day\" }\nacquisition_channel = {}\nis_employee = {}\n\n[semantic_model.customers.metrics]\ncustomer_count = { agg = \"count_distinct\", expr = \"customer_id\" }\n",
                to: "\n[semantic_model.customers.columns]\ncustomer_id = \"BIGINT\"\nregion_id = \"BIGINT\"\nsigned_up_at = \"TIMESTAMP\"\nacquisition_channel = \"VARCHAR\"\nis_employee = \"BOOLEAN\"\n\n[semantic_model.customers.entities]\ncustomer = { type = \"primary\", expr = \"customer_id\" }\nregion = { type = \"foreign\", expr = \"region_id\" }\n\n[semantic_model.customers.dimensions]\nsigned_up_at = { type = \"time\", granularity = \"day\" }\nacquisition_channel = {}\nis_employee = {}\n\n[semantic_model.customers.metrics]\ncustomer_count = { agg = \"count_distinct\", expr = \"customer_id\" }\npaying_customers = { agg = \"count_distinct\", expr = \"customer_id\", filter = \"customer_plans.plan_tier <> 'free'\" }\n",
            },
            expected_diagnostics: &[(
                DiagnosticCode::NoJoinPath,
                "set default_time_dimension = \"signed_up_at\" on model \"customers\"",
            )],
        },
    ];
    for test_case in test_cases {
        let shop = edited_shop(&test_case.edit);
        let found = diagnostics(shop.path());
        let codes: Vec<DiagnosticCode> = found.iter().map(|diagnostic| diagnostic.code).collect();
        let expected_codes: Vec<DiagnosticCode> = test_case
            .expected_diagnostics
            .iter()
            .map(|(code, _)| *code)
            .collect();
        assert_eq!(
            codes, expected_codes,
            "{}: {found:#?}",
            test_case.description
        );
        let severities: Vec<Severity> =
            found.iter().map(|diagnostic| diagnostic.severity).collect();
        assert_eq!(
            severities,
            vec![Severity::Error; test_case.expected_diagnostics.len()],
            "{}",
            test_case.description
        );
        assert_eq!(
            missing_fragments(&found, test_case.expected_diagnostics),
            Vec::<String>::new(),
            "{}",
            test_case.description
        );
    }
}

#[test]
fn given_an_unreadable_project_when_loading_then_loading_stops_with_its_error() {
    let test_cases = [
        LoadFailureTestCase {
            description: "a misspelled key",
            source: edited(ShopEdit {
                file: "semantic/sales.toml",
                from: "default_time_dimension = \"refunded_at\"",
                to: "default_time_dimensions = \"refunded_at\"",
            }),
            expected_error: "unknown field `default_time_dimensions`",
        },
        LoadFailureTestCase {
            description: "a directory without a project file",
            source: without("sqlmetric.toml"),
            expected_error: "has no sqlmetric.toml",
        },
    ];
    for test_case in test_cases {
        let directory = project(&test_case.source);
        let error: Option<String> = sqlmetric::load_project(directory.path())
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
