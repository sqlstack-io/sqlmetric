//! `filter_condition`: a structured filter as the condition a query filters by, its values as literals.

use crate::context::_helpers::literals::parenthesized_literal;
use crate::context::_helpers::placeholders::is_word;
use crate::context::errors::ContextError;
use crate::context::models::QueryFilter;
use crate::context::types::FilterOp;

/// `filter` as a condition on its dimension, such as `customer__region = ('EMEA')`, each value written as a SQL literal of its type, as `@@CTX` values are, so no value is read as SQL; fails when the dimension is not a plain reference, such as `orders.country` or `metric_time__month`, or the values do not fit the operator: one for a comparison, two for `between`, at least one for `in` and `not in`, and none for `is null` and `is not null`.
pub fn filter_condition(filter: &QueryFilter) -> Result<String, ContextError> {
    let dimension: &str = &filter.dimension;
    let literal_word: bool = ["true", "false", "null"]
        .iter()
        .any(|word: &&str| dimension.eq_ignore_ascii_case(word));
    if literal_word || !dimension.split('.').all(is_word) {
        return Err(ContextError::Invalid(format!(
            "filter dimension \"{dimension}\" is not a reference such as orders.country or metric_time__month"
        )));
    }
    let literals: Vec<String> = filter
        .values
        .iter()
        .map(parenthesized_literal)
        .collect::<Result<Vec<String>, ContextError>>()?;
    let operator: &str = filter.op.sql();
    match (filter.op, literals.as_slice()) {
        (FilterOp::IsNull | FilterOp::IsNotNull, []) => Ok(format!("{dimension} {operator}")),
        (FilterOp::Between, [low, high]) => Ok(format!("{dimension} BETWEEN {low} AND {high}")),
        (FilterOp::In | FilterOp::NotIn, [_, ..]) => {
            Ok(format!("{dimension} {operator} ({})", literals.join(", ")))
        }
        (
            FilterOp::Equal
            | FilterOp::NotEqual
            | FilterOp::Less
            | FilterOp::LessOrEqual
            | FilterOp::Greater
            | FilterOp::GreaterOrEqual,
            [value],
        ) => Ok(format!("{dimension} {operator} {value}")),
        (op, values) => Err(ContextError::Invalid(format!(
            "filter operator \"{}\" takes {}, not {}",
            op.name(),
            op.arity(),
            values.len()
        ))),
    }
}
