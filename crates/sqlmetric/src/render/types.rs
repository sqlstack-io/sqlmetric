//! Output formats.

/// How a catalog, a definition, a compiled query or a compile summary is written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// Text for people.
    Text,
    /// Indented JSON for programs.
    Json,
}

/// How a query's rows are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowFormat {
    /// Aligned columns under a header and a rule.
    Table,
    /// CSV with a header row; nulls are empty.
    Csv,
    /// A JSON array of one-line objects, metric values as numbers where a JSON number holds them exactly.
    Json,
}
