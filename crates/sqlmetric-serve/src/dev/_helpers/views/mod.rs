//! The semantic views clients read: their tables, their columns typed through the warehouse, Arrow types and filter text.

pub(crate) mod arrow_types;
pub(crate) mod filter_text;
pub(crate) mod view_columns;
pub(crate) mod view_source;
pub(crate) mod view_table;
