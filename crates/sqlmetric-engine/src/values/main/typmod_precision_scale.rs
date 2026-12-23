//! `typmod_precision_scale`: the precision and scale PostgreSQL 17 unpacks from a `numeric` type modifier.

use crate::constants::VARHDRSZ;

/// The precision and scale a `numeric(p, s)` type modifier holds; the scale may be negative.
pub(crate) fn typmod_precision_scale(typmod: i32) -> (i32, i32) {
    let packed: i32 = typmod - VARHDRSZ;
    let scale: i32 = ((packed & 0x7ff) ^ 1024) - 1024;
    ((packed >> 16) & 0xffff, scale)
}
