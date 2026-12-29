//! `reduced_joins`: the conditions of a query that make PostgreSQL 17 reduce an outer join below them, as `reduce_outer_joins` does.

use crate::bind::_helpers::relations::flatten::plain_side;
use crate::bind::_helpers::relations::grouped::substituted;
use crate::bind::_helpers::relations::windowed::has_sublink;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::models::{Bound, Expr, JoinSide, OuterJoin, ScopeColumn};
use crate::eval::main::strict::strict;

/// The conditions of `restriction`, the conditions reading only the outer join's base at column `start`, that can fail and reject NULL on a side the join can make NULL (`rejects_nulls`), reading only that side, for each side over its columns: PostgreSQL 17's `reduce_outer_joins` turns the join inner on that side under them, and `distribute_qual_to_rels` then computes them on each of that side's rows before the join. They still filter above the join, where they hold for no row the join makes NULL. The engine follows this only where PostgreSQL computes nothing else first: the join is `alone` in its `FROM` list, both its sides are plain relations (`plain_side`), its `ON` conditions hold no filter of that side alone (`filters_side`), which PostgreSQL would also compute on the side's rows and, being cheaper, could compute first, and every condition of `restriction` reading that side is such a condition. Anything else, such as a one-row `VALUES` PostgreSQL reads as constants, or an equality it derives through them, which filter the side or empty the query first, keeps the conditions above the join only, as before.
pub(crate) fn reducing_below(
    join: &OuterJoin,
    start: usize,
    restriction: &[Bound],
    alone: bool,
) -> [Vec<Bound>; 2] {
    let offset: usize = join.left.scope.len();
    let nullable: [bool; 2] = match join.side {
        JoinSide::Left => [false, true],
        JoinSide::Right => [true, false],
        JoinSide::Full => [true, true],
    };
    let mut found: [Vec<Bound>; 2] = [Vec::new(), Vec::new()];
    if !alone || !plain_side(&join.left) || !plain_side(&join.right) {
        return found;
    }
    for (index, (side, from)) in [(&join.left, 0), (&join.right, offset)]
        .into_iter()
        .enumerate()
    {
        let columns = start + from..start + from + side.scope.len();
        let reads_side =
            |qual: &&Bound| qual.columns().iter().any(|column| columns.contains(column));
        let reduces = |qual: &&Bound| {
            fallible(qual)
                && qual.columns().iter().all(|column| columns.contains(column))
                && !qual.volatile()
                && !has_sublink(qual)
                && rejects_nulls(qual, true)
        };
        let reading: Vec<&Bound> = restriction.iter().filter(reads_side).collect();
        let filtered: bool = filters_side(&join.on, from..from + side.scope.len());
        if !nullable[index] || filtered || reading.is_empty() || !reading.iter().all(reduces) {
            continue;
        }
        let scope: Vec<ScopeColumn> = side.scope.clone();
        found[index] = reading
            .into_iter()
            .map(|qual| substituted(&qual.reindexed(&|column| column - start - from), &scope))
            .collect();
    }
    found
}

/// Whether a condition of `on`, an outer join's `ON` conditions, or a term of one joined by `AND` (`conjuncts`), reads columns and only those of `side`, one side's columns in the join's.
fn filters_side(on: &[Bound], side: std::ops::Range<usize>) -> bool {
    on.iter()
        .flat_map(conjuncts)
        .any(|term| reads_only(term, &side))
}

/// Whether `term` reads columns, all of them in `side`.
fn reads_only(term: &Bound, side: &std::ops::Range<usize>) -> bool {
    let columns = term.columns();
    !columns.is_empty() && columns.iter().all(|column| side.contains(column))
}

/// The terms `bound` joins by `AND`, or `bound` itself.
fn conjuncts(bound: &Bound) -> Vec<&Bound> {
    match &bound.expr {
        Expr::And(left, right) => [conjuncts(left), conjuncts(right)].concat(),
        _ => vec![bound],
    }
}

/// Whether `bound`, reading columns of one side of an outer join, is NULL, or at the top of a condition (`top`) also false, whenever those columns are NULL, as PostgreSQL 17's `find_nonnullable_rels` finds a condition that rejects NULL there: a column; a strict operator, function or cast of such an expression; an `AND` with one such side at the top, else both; an `OR` of two; `NOT` of one; and, at the top, `IS NOT NULL`, `IS TRUE` or `IS NOT FALSE` of one.
fn rejects_nulls(bound: &Bound, top: bool) -> bool {
    let inner = |input: &Bound| rejects_nulls(input, false);
    match &bound.expr {
        Expr::Column(_) => true,
        Expr::Cast(input) | Expr::Not(input) => inner(input),
        Expr::Call(op, args) => strict(*op) && args.iter().any(inner),
        Expr::External(function, args) => function.0.strict() && args.iter().any(inner),
        Expr::And(left, right) if top => rejects_nulls(left, true) || rejects_nulls(right, true),
        Expr::And(left, right) => inner(left) && inner(right),
        Expr::Or(left, right) => rejects_nulls(left, top) && rejects_nulls(right, top),
        Expr::IsNull(input, true)
        | Expr::IsTruth(input, Some(true), false)
        | Expr::IsTruth(input, Some(false), true) => top && inner(input),
        _ => false,
    }
}
