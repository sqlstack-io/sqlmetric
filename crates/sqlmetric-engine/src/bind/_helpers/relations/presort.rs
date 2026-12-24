//! What PostgreSQL 17 presorts an aggregation's input by: each aggregate's sort keys, and which aggregates it considers.

use crate::bind::main::foldable::foldable;
use crate::bind::models::{Aggregate, Bound, Expr, SortKey};
use crate::values::models::PgType;

/// The keys an aggregate with `DISTINCT` or `ORDER BY` sorts its rows by, each the expression over the input row it reads, as PostgreSQL 17's `make_pathkeys_for_sortclauses` gives them: a key repeating an earlier one's expression, or reading no column, which PostgreSQL finds redundant, left out.
pub(crate) fn aggregate_keys(aggregate: &Aggregate) -> Vec<(Bound, SortKey)> {
    let mut keys: Vec<(Bound, SortKey)> = Vec::with_capacity(aggregate.order.len());
    for key in &aggregate.order {
        let column: usize = key.comparison.column;
        let expr: &Bound = match column.checked_sub(aggregate.args.len()) {
            None => &aggregate.args[column],
            Some(place) => &aggregate.order_exprs[place],
        };
        let constant: bool = expr.columns().is_empty() && !expr.volatile();
        if !constant && keys.iter().all(|(earlier, _)| earlier != expr) {
            keys.push((expr.clone(), key.clone()));
        }
    }
    keys
}

/// Whether no key of `keys` calls a volatile function, which would make its aggregate sort its own rows.
pub(crate) fn stable(keys: &[(Bound, SortKey)]) -> bool {
    keys.iter().all(|(expr, _)| !expr.volatile())
}

/// Whether `bound`, an argument of an aggregate with a `FILTER`, is one PostgreSQL 17 presorts by: a column or a constant, through a cast between `integer` and `oid`, which it makes as a relabelling; an expression its planner folds, reading no parameter, is a constant by then.
fn plain_operand(bound: &Bound) -> bool {
    let folded = || {
        foldable(bound)
            && bound
                .descendants()
                .iter()
                .all(|each| !matches!(each.expr, Expr::Parameter(_)))
    };
    match &bound.expr {
        Expr::Column(_) | Expr::Constant(_) => true,
        _ if folded() => true,
        Expr::Cast(input) => {
            matches!(
                (input.sql_type.pg_type, bound.sql_type.pg_type),
                (PgType::Int4, PgType::Oid) | (PgType::Oid, PgType::Int4)
            ) && plain_operand(input)
        }
        _ => false,
    }
}

/// Whether PostgreSQL 17 considers `aggregate` when it presorts: one with `DISTINCT` or `ORDER BY`, and with a `FILTER` only when each of its arguments and `ORDER BY` expressions is a plain operand, so the sort never computes what the `FILTER` would have kept from failing.
pub(crate) fn presortable(aggregate: &Aggregate) -> bool {
    !aggregate.order.is_empty()
        && (aggregate.filter.is_none()
            || aggregate
                .args
                .iter()
                .chain(&aggregate.order_exprs)
                .all(plain_operand))
}
