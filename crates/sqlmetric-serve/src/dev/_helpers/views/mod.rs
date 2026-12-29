//! The semantic views callers read: their columns typed through the warehouse as Arrow types, and the catalogs and generations that hold them.

pub(crate) mod arrow_types;
pub(crate) mod caller_catalog;
pub(crate) mod generation;
pub(crate) mod view_columns;
pub(crate) mod view_table;
