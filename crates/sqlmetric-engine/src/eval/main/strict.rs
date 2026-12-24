//! `strict`: whether a function answers NULL whenever an argument is NULL.

use crate::bind::models::Op;
use crate::eval::_helpers::strings::functions::reads_nulls;

/// Whether `op` is strict in PostgreSQL 17, answering NULL without being called when an argument is NULL: every operator and function the engine computes but `concat`, `concat_ws` and `quote_nullable`.
pub(crate) fn strict(op: Op) -> bool {
    !reads_nulls(op)
}
