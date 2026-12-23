//! `numeric_typmod`: the type modifier PostgreSQL 17 packs `numeric(precision, scale)` into.

use crate::constants::VARHDRSZ;

/// The type modifier of `numeric(precision, scale)`.
pub(crate) fn numeric_typmod(precision: i32, scale: i32) -> i32 {
    ((precision << 16) | (scale & 0x7ff)) + VARHDRSZ
}
