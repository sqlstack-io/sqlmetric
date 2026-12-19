//! The caller context map.

use std::collections::BTreeMap;

use crate::context::models::ContextValue;

/// The caller context by key, such as a token's claims or `--context region=EMEA`.
pub type QueryContext = BTreeMap<String, ContextValue>;
