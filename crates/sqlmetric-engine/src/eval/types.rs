//! The interface expressions read their subqueries' rows through.

use std::rc::Rc;

use crate::bind::models::Sublink;
use crate::errors::EngineError;
use crate::values::models::Value;

/// What computes the rows of a statement's subqueries in expressions, each once, the first time it is needed, as PostgreSQL runs an initplan or builds a hashed subplan.
pub(crate) trait Sublinks: std::fmt::Debug {
    /// The first `limit` rows of `sublink`'s query, computed when first asked for and kept.
    fn rows(&self, sublink: &Sublink, limit: usize) -> Result<Rc<Vec<Vec<Value>>>, EngineError>;
}
