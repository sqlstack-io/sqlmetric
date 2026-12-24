//! What an expression is evaluated over.

use crate::values::models::Value;

/// The statement's parameters, and the row a plan step reads, whose columns `Expr::Column` reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inputs<'a> {
    pub(crate) parameters: &'a [Value],
    pub(crate) row: &'a [Value],
}
