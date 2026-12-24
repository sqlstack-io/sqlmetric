//! What an expression is evaluated over.

use num_bigint::BigInt;

use crate::values::models::Value;

/// The statement's parameters, and the row a plan step reads, whose columns `Expr::Column` reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Inputs<'a> {
    pub(crate) parameters: &'a [Value],
    pub(crate) row: &'a [Value],
}

/// What an exact aggregate has read of a group, as PostgreSQL's `NumericAggState` keeps it: the finite values read, their sum and the sum of their squares at `scale` places and twice it, and whether a NaN, an infinity or a negative infinity came.
#[derive(Clone, Debug, Default)]
pub(crate) struct ExactSums {
    pub(crate) count: i64,
    pub(crate) sum: BigInt,
    pub(crate) squares: BigInt,
    pub(crate) scale: u32,
    pub(crate) specials: [bool; 3],
}
