//! Join paths in the shop project: its diamond and its role-played addresses.

use sqlmetric::graph::main::join_paths::join_paths;

use crate::helpers::shop;
use crate::test_types::JoinTestCase;

#[test]
fn given_shop_models_when_finding_join_paths_then_every_simple_path_is_listed() {
    let project = shop();
    let test_cases = [
        JoinTestCase {
            description: "regions sit at the bottom of a diamond through customers and stores",
            from: "orders",
            to: "regions",
            expected_paths: vec![
                "orders -customer-> customers -region-> regions",
                "orders -store-> stores -region-> regions",
            ],
        },
        JoinTestCase {
            description: "addresses play two roles",
            from: "orders",
            to: "addresses",
            expected_paths: vec!["orders -bill_to-> addresses", "orders -ship_to-> addresses"],
        },
        JoinTestCase {
            description: "a refund reaches its customer through its order",
            from: "refunds",
            to: "customers",
            expected_paths: vec!["refunds -order-> orders -customer-> customers"],
        },
        JoinTestCase {
            description: "a dimension does not join back to its facts",
            from: "customers",
            to: "orders",
            expected_paths: Vec::new(),
        },
    ];
    for test_case in test_cases {
        let paths: Vec<String> = join_paths(&project, test_case.from, test_case.to)
            .iter()
            .map(ToString::to_string)
            .collect();
        assert_eq!(paths, test_case.expected_paths, "{}", test_case.description);
    }
}
