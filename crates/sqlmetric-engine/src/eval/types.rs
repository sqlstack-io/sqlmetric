//! The interface expressions read their subqueries' rows through.

use std::rc::Rc;
use std::sync::atomic::AtomicBool;

use crate::bind::models::Sublink;
use crate::errors::EngineError;
use crate::values::models::Value;

/// What computes the rows of a statement's subqueries in expressions: one reading no column of the query around it once, the first time it is needed, as PostgreSQL runs an initplan or builds a hashed subplan; a correlated one again each time, as PostgreSQL reruns a SubPlan for each row.
pub(crate) trait Sublinks: std::fmt::Debug {
    /// The first `limit` rows of `sublink`'s query, its `Expr::Outer` reading `outer`: computed when first asked for and kept when it reads none, else computed each time.
    fn rows(
        &self,
        sublink: &Sublink,
        outer: &[Value],
        limit: usize,
    ) -> Result<Rc<Vec<Vec<Value>>>, EngineError>;

    /// Each row of `sublink`'s query, a correlated one's, its `Expr::Outer` reading `outer`, passed to `each` in turn until `each` answers true, as PostgreSQL's `ExecScanSubPlan` reads a SubPlan's rows: rows after that are never computed.
    fn scan(
        &self,
        sublink: &Sublink,
        outer: &[Value],
        each: &mut dyn FnMut(&[Value]) -> Result<bool, EngineError>,
    ) -> Result<(), EngineError>;

    /// The values of the query around the subquery whose rows are being computed, which its `Expr::Outer` reads; none outside a correlated subquery.
    fn outer(&self) -> &[Value];

    /// The statement's cancel flag: once set, no step computes another row or value, and the warehouse stops a metric query it is reading.
    fn cancelled(&self) -> &AtomicBool;
}
