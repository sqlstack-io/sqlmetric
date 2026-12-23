//! What a session sets about how values are written to its client.

/// The session settings PostgreSQL 17's output functions read: `extra_float_digits` for floats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireSettings {
    pub extra_float_digits: i8,
}
