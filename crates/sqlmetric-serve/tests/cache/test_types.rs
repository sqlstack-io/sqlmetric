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

/// Files of other programs in the cache directory, and an answer kept beside them in a cache with no room.
pub(crate) struct ForeignFileTestCase {
    pub description: &'static str,
    pub names: &'static [&'static str],
    pub expected_present: bool,
}

/// An answer file holding `contents`, which the cache did not write, asked twice, with how often it is computed and whether the first ask reports a problem.
pub(crate) struct DamagedAnswerTestCase {
    pub description: &'static str,
    pub contents: &'static [u8],
    pub expected_computes: usize,
    pub expected_problem: bool,
}
