//! Names read by expressions.

/// A column-like name an expression reads, split at its dots.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// The parts, such as `["orders", "revenue"]` for `orders.revenue`.
    pub parts: Vec<String>,
}

impl Reference {
    /// The name as written, with its parts joined by dots.
    pub fn dotted(&self) -> String {
        self.parts.join(".")
    }
}
