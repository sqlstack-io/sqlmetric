//! The types dev names apart from its models.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The connection's settings as `current_setting` reads them for one statement: those as it is bound, which dev replaces with those as its rows run before each `Execute` of a prepared statement, so a `SET` between runs applies.
pub(crate) type SettingsSlot = Arc<Mutex<Arc<HashMap<String, String>>>>;
