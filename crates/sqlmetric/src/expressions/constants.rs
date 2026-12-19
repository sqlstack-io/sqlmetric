//! Expression constants.

/// The syntax nodes that read rows other than the expression's own: queries, tables and table functions.
pub(crate) const ROW_READERS: &[&str] = &[
    "select",
    "subquery",
    "exists",
    "union",
    "intersect",
    "except",
    "values",
    "table",
    "unnest",
    "lateral",
    "table_from_rows",
    "columns",
    "pivot",
    "unpivot",
    "pipe_operator",
    "session",
];

/// The DuckDB functions that read the session's settings, variables or query text rather than the row.
pub(crate) const SESSION_READERS: &[&str] =
    &["current_setting", "getvariable", "current_query", "getenv"];
