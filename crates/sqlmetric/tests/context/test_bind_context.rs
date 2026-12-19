//! Binding caller context values into conditions as literals.

use sqlmetric::context::models::ContextValue;

use crate::helpers::bound;
use crate::test_types::BindContextTestCase;

#[test]
fn given_conditions_when_binding_the_context_then_only_placeholders_become_literals() {
    let region = || vec![("region", ContextValue::Text("O'Hare".to_owned()))];
    let test_cases = [
        BindContextTestCase {
            description: "a text value with a quote is one string literal",
            condition: "customer__region__region_name = @@CTX:region",
            context: region(),
            expected_bound: "customer__region__region_name = ('O''Hare')",
        },
        BindContextTestCase {
            description: "a placeholder inside a string literal is text, not a placeholder",
            condition: "note = '@@CTX:region' AND x = @@CTX:region",
            context: region(),
            expected_bound: "note = '@@CTX:region' AND x = ('O''Hare')",
        },
        BindContextTestCase {
            description: "a placeholder inside an escape string is text",
            condition: "note = E'it\\'s @@CTX:region' AND x = 1",
            context: Vec::new(),
            expected_bound: "note = E'it\\'s @@CTX:region' AND x = 1",
        },
        BindContextTestCase {
            description: "a placeholder inside a quoted name or a comment is not read",
            condition: "\"@@CTX:region\" = 1 -- @@CTX:missing",
            context: Vec::new(),
            expected_bound: "\"@@CTX:region\" = 1 -- @@CTX:missing",
        },
        BindContextTestCase {
            description: "a negative number after a minus stays an operand, not a comment",
            condition: "amount -@@CTX:offset > 0",
            context: vec![("offset", ContextValue::Integer(-5))],
            expected_bound: "amount -(-5) > 0",
        },
        BindContextTestCase {
            description: "booleans and decimals keep their types",
            condition: "is_employee = @@CTX:staff AND amount >= @@CTX:floor",
            context: vec![
                ("staff", ContextValue::Boolean(false)),
                ("floor", ContextValue::Decimal("-12.50".to_owned())),
            ],
            expected_bound: "is_employee = (FALSE) AND amount >= (-12.50)",
        },
        BindContextTestCase {
            description: "a decimal that is not digits is refused, not spliced",
            condition: "amount >= @@CTX:floor",
            context: vec![("floor", ContextValue::Decimal("1) OR (1=1".to_owned()))],
            expected_bound: "error: context value \"1) OR (1=1\" is not a decimal number",
        },
        BindContextTestCase {
            description: "a text value with a NUL is refused",
            condition: "customer__region__region_name = @@CTX:region",
            context: vec![("region", ContextValue::Text("DACH\0x".to_owned()))],
            expected_bound: "error: a context value holds a NUL character, which SQL text cannot",
        },
        BindContextTestCase {
            description: "a key the context does not hold refuses the condition",
            condition: "customer__region__region_name = @@CTX:region",
            context: Vec::new(),
            expected_bound: "error: the caller context has no \"region\"",
        },
        BindContextTestCase {
            description: "a placeholder without a key",
            condition: "region = @@CTX",
            context: region(),
            expected_bound: "error: \"region = @@CTX\" has a @@CTX placeholder without a key; write @@CTX:<key>",
        },
    ];
    for test_case in test_cases {
        assert_eq!(
            bound(test_case.condition, &test_case.context),
            test_case.expected_bound,
            "{}",
            test_case.description
        );
    }
}
