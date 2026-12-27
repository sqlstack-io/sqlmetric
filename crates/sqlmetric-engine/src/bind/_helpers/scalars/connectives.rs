//! `AND` and `OR` simplified as PostgreSQL 17's `simplify_and_arguments` and `simplify_or_arguments` simplify them before it reads a row: a part that folds to the value settling the list, `false` for `AND` and `true` for `OR`, replaces the whole list, so the parts after it are never computed.

use crate::bind::_helpers::relations::windowed::calls_window;
use crate::bind::_helpers::scalars::costs::fold_can_fail;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{AggregateContext, Binder, Bound, Expr, Unbound};
use crate::constants::GROUP_BY_CLAUSE;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::models::{PgType, Value};

/// The parts of `bound`, an `AND` when `and`, else an `OR`, nested lists of the same connective flattened, in order.
fn parts(bound: &Bound, and: bool) -> Vec<&Bound> {
    match (&bound.expr, and) {
        (Expr::And(left, right), true) | (Expr::Or(left, right), false) => {
            [parts(left, and), parts(right, and)].concat()
        }
        _ => vec![bound],
    }
}

impl Binder<'_> {
    /// `bound`, an `AND` or `OR`, as the constant settling it when one of its parts folds to that value; else as it is. A part that fails to fold leaves the list as it is, so the engine's folds raise that error where PostgreSQL's planner does. A settled list whose parts are not `droppable` is kept in `dropped` until the query's grouping is known, or in `settled_groups` when it is a `GROUP BY` item, so a list in `dropped` written as it is reads grouped columns; the statement is refused when one calls a window function, which keeps PostgreSQL from pulling the query up, or when a part before the settling one has a folded piece that can fail, since PostgreSQL folds those first.
    pub(crate) fn simplified_connective(&mut self, bound: Bound) -> Result<Bound, Unbound> {
        let and: bool = matches!(bound.expr, Expr::And(..));
        let settling: Value = Value::Bool(!and);
        let mut folds_fail: bool = false;
        for part in parts(&bound, and) {
            let constant: bool = foldable(part)
                && !part
                    .descendants()
                    .iter()
                    .any(|each| matches!(each.expr, Expr::Parameter(_)));
            if !constant {
                folds_fail |= fold_can_fail(part);
                continue;
            }
            let inputs: Inputs = Inputs {
                parameters: &[],
                row: &[],
                sublinks: None,
            };
            let Ok(value) = evaluate(part, &inputs, &self.session) else {
                return Ok(bound);
            };
            if value != settling {
                continue;
            }
            if folds_fail || calls_window(&bound) {
                return Err(Unbound::Unsupported);
            }
            if !self.droppable(&bound) {
                match self.aggregates == AggregateContext::Refused(GROUP_BY_CLAUSE) {
                    true => self.settled_groups.push(bound),
                    false => self.dropped.push(bound),
                }
            }
            return Ok(Bound {
                expr: Expr::Constant(settling),
                sql_type: plain(PgType::Bool),
            });
        }
        Ok(bound)
    }

    /// Whether the parts of `bound` may be dropped while binding without a check once the query's grouping is known: none calls an aggregate, which groups the query, and none reads a column, unless it is bound where grouping never applies, in `WHERE`, `ON`, `FILTER` or an aggregate's arguments.
    fn droppable(&self, bound: &Bound) -> bool {
        let per_row: bool = match self.aggregates {
            AggregateContext::Refused(clause) => clause != GROUP_BY_CLAUSE,
            AggregateContext::Nested => true,
            _ => false,
        };
        bound.descendants().iter().all(|each| match each.expr {
            Expr::Aggregate(_) | Expr::Window(_) => false,
            Expr::Column(_) => per_row,
            _ => true,
        })
    }
}
