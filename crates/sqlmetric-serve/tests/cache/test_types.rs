//! The cases the result cache tests run.

use std::time::Duration;

/// Two identical asks of one key, with the cache's ttl and whether the first answer may be kept, and how many times the answer is computed.
pub(crate) struct ComputeTestCase {
    pub description: &'static str,
    pub ttl: Option<Duration>,
    pub keep: bool,
    pub expected_computes: usize,
}

/// Callers asking one key at once, and how many times it is computed.
pub(crate) struct FlightTestCase {
    pub description: &'static str,
    pub callers: usize,
    pub expected_computes: usize,
}

/// Keys asked in order, each with its answer's seed, in a cache with room for `room_halves` halves of one answer, and the keys it keeps.
pub(crate) struct EvictionTestCase {
    pub description: &'static str,
    pub asks: &'static [(&'static str, i64)],
    pub room_halves: u64,
    pub expected_kept: &'static [&'static str],
}

/// Two lists of key parts, and whether they share a key.
pub(crate) struct KeyTestCase {
    pub description: &'static str,
    pub left: &'static [&'static str],
    pub right: &'static [&'static str],
    pub expected_same: bool,
}
