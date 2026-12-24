//! What an expression is evaluated over.

use num_bigint::BigInt;

use crate::eval::types::Sublinks;
use crate::values::models::Value;

/// The statement's parameters, the row a plan step reads, whose columns `Expr::Column` reads, and where the rows of the subqueries in its expressions are computed; none where no subquery can be, as in folding and sorting.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inputs<'a> {
    pub(crate) parameters: &'a [Value],
    pub(crate) row: &'a [Value],
    pub(crate) sublinks: Option<&'a dyn Sublinks>,
}

/// What an exact aggregate has read of a group, as PostgreSQL's `NumericAggState` keeps it: the finite values read, their sum and the sum of their squares at `scale` places and twice it, and how many NaNs, infinities and negative infinities came.
#[derive(Clone, Debug, Default)]
pub(crate) struct ExactSums {
    pub(crate) count: i64,
    pub(crate) sum: BigInt,
    pub(crate) squares: BigInt,
    pub(crate) scale: u32,
    pub(crate) specials: [i64; 3],
}
