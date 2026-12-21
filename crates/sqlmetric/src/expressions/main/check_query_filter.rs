//! `check_query_filter`: whether a caller's filter keeps to the expressions a query may send.

use sqlbabel_syntax::{Expression, ExpressionWalk};

use crate::expressions::_helpers::readers::parsed_expression;
use crate::expressions::constants::{FILTER_FUNCTIONS, FILTER_NODE_KINDS};
use crate::expressions::errors::ExpressionError;

/// Fails unless `sql` is one expression built only from names, literals, operators, `CASE`, casts and the allowed pure scalar functions. A query's own filters come from callers, so this allowlist applies to them; the project's own expressions are its author's and keep the wider check of `expression_references`.
pub fn check_query_filter(sql: &str) -> Result<(), ExpressionError> {
    let statement: &Expression = &parsed_expression(sql)?;
    for node in statement
        .dfs()
        .filter(|node| !std::ptr::eq(*node, statement))
    {
        let refused: Option<String> = match node {
            Expression::Function(function) => {
                let name: String = function.name.to_lowercase();
                (!FILTER_FUNCTIONS.contains(&name.as_str()))
                    .then(|| format!("the function {name}()"))
            }
            Expression::Annotated(annotated)
                if annotated.type_assertion.is_some() || annotated.type_like.is_some() =>
            {
                Some("a typed expression marker".to_owned())
            }
            other => {
                let kind: &str = other.variant_name();
                (!FILTER_NODE_KINDS.contains(&kind)).then(|| format!("a {kind} node"))
            }
        };
        if let Some(refused) = refused {
            return Err(ExpressionError {
                message: format!(
                    "a query's filter takes columns, literals, operators, CASE, casts and the listed scalar functions; {refused} is not allowed"
                ),
            });
        }
    }
    Ok(())
}
