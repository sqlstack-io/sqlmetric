//! `AND` and `OR` simplified as PostgreSQL 17's `simplify_and_arguments` and `simplify_or_arguments` simplify them before it reads a row: a part that folds to the value settling the list, `false` for `AND` and `true` for `OR`, replaces the whole list, so the parts after it are never computed.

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
    /// `bound`, an `AND` or `OR`, as the constant settling it when one of its parts folds to that value; else as it is. A part that fails to fold leaves the list as it is, so the engine's folds raise that error where PostgreSQL's planner does. The statement falls back when the list settles but a part it drops is not `droppable`, or a part before the settling one has a folded piece that can fail, since PostgreSQL folds those first.
    pub(crate) fn simplified_connective(&self, bound: Bound) -> Result<Bound, Unbound> {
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
            if folds_fail || !self.droppable(&bound) {
                return Err(Unbound::Unsupported);
            }
            return Ok(Bound {
                expr: Expr::Constant(settling),
                sql_type: plain(PgType::Bool),
            });
        }
        Ok(bound)
    }

    /// Whether the parts of `bound` may be dropped while binding, before PostgreSQL's parse analysis has checked them: none calls an aggregate or window function, which decide whether and how the query groups, and none reads a column, unless it is bound where grouping never applies, in `WHERE`, `ON`, `FILTER` or an aggregate's arguments.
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
