//! A `FROM` clause flattened as PostgreSQL 17's planner flattens it: simple subqueries, one-row `VALUES` and common table expressions read once pulled up into the query, so only what PostgreSQL evaluates is evaluated; then the plan reading it, each condition applied where PostgreSQL applies it, in the order its costs give.

use std::sync::Arc;

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::TableRef;
use sqlbabel_syntax::expressions::queries::models::{Join, Select, Values};

use crate::bind::_helpers::relations::grouped::substituted;
use crate::bind::_helpers::relations::metric_groups::refused;
use crate::bind::_helpers::relations::queries::{column, plain_select, plain_table, renamed_names};
use crate::bind::_helpers::relations::set_projection::returns_set;
use crate::bind::_helpers::relations::windowed::{calls_window, has_sublink, window_outputs};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::costs::qual_cost;
use crate::bind::_helpers::scalars::costs::{
    column_spans, fallible, fallible_over, folds_can_fail,
};
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    Aggregate, AggregateFunction, Base, Binder, Bound, BoundQuery, CteRole, Expr, Flat, JoinSide,
    Op, OuterJoin, Plan, ScopeColumn, SetOperation, Source, Sublink, SublinkKind, Unbound,
};
use crate::constants::{MAX_PRODUCT_ROWS, PAIRWISE_JOIN_RELATIONS, PG_CATALOG};
use crate::eval::main::evaluate::evaluate;
use crate::eval::main::strict::strict;
use crate::eval::models::Inputs;
use crate::execute::models::SemanticView;
use crate::values::models::{PgType, Session, SqlType, Value};

/// Whether PostgreSQL pulls `select` up into the query reading it, as `is_simple_subquery` decides from its clauses: no `GROUP BY`, `HAVING`, `DISTINCT`, `ORDER BY`, row limit or `WITH`. Its output columns must also call no volatile function or aggregate, which the caller checks once they are bound.
fn simple_select(select: &Select) -> bool {
    plain_select(select)
        && select.group_by.is_none()
        && select.having.is_none()
        && !select.distinct
        && select.distinct_on.is_none()
        && select.order_by.is_none()
        && select.limit.is_none()
        && select.offset.is_none()
        && select.fetch.is_none()
        && select.with.is_none()
}

/// `piece`, a `FROM` item, joined after `flat`: its columns and conditions moved past `flat`'s columns.
pub(crate) fn joined(mut flat: Flat, piece: Flat) -> Flat {
    let offset: usize = flat.bases.iter().map(|base| base.width).sum();
    let moved = |index: usize| index + offset;
    flat.scope
        .extend(piece.scope.into_iter().map(|column| ScopeColumn {
            expr: column.expr.reindexed(&moved),
            ..column
        }));
    for group in &piece.quals {
        flat.quals
            .push(group.iter().map(|qual| qual.reindexed(&moved)).collect());
    }
    flat.bases.extend(piece.bases);
    flat.values.extend(piece.values);
    flat.folded.extend(piece.folded);
    flat
}

/// Whether `flat` joins the rows of two relations or more, an outer join counting as two, so PostgreSQL's cost-based join order and method decide the order of its rows.
pub(crate) fn joins_rows(flat: &Flat) -> bool {
    flat.bases
        .iter()
        .map(|base| match base.source {
            Source::OneRow => 0,
            Source::OuterJoin(_) => 2,
            _ => 1,
        })
        .sum::<usize>()
        > 1
}

/// A condition reading several relations: the relations it reads, whether it can fail, and, when it is an equality of two plain columns, the join key PostgreSQL merges into an equivalence class and the engine joins by, each column with its relation. Any other equality, such as `a.x * 0 = c.x * 0`, does not stand in for the key PostgreSQL derives.
type Spanning = (Vec<usize>, bool, Option<[(usize, usize); 2]>);
/// Columns PostgreSQL treats as equal, each with its relation.
type EquivalenceClass = Vec<(usize, usize)>;

/// Whether a condition in `spanning` can fail without the engine joining its relations by every equality PostgreSQL derives between them: PostgreSQL may derive one from equalities through another relation, and never compute the condition for pairs the engine would. A semi-join whose equalities `semi_join_equalities` cannot see (`semi_joined`) hides them inside its subquery, and a column of one relation's own equality in `restrictions` that `implied` derives nothing from, `pinned`, such as `b.k = b.m + 1`, lets PostgreSQL derive a condition on every column of its class, so a condition that can fail beside either is unlinked, as is one whose relations are linked to a relation that keeps rows out by a condition the engine does not carry over to them (`widened`). Two columns of one relation that a restriction equates, written or `implied`, count as one.
fn unlinked_failing(
    spanning: &[Spanning],
    (restrictions, settled): (&[Vec<Bound>], &[usize]),
    semi_joined: bool,
) -> bool {
    let mut keys: Vec<[(usize, usize); 2]> =
        spanning.iter().filter_map(|(_, _, key)| *key).collect();
    let classes: Vec<EquivalenceClass> = equivalence_classes(&keys);
    for (relation, quals) in restrictions.iter().enumerate() {
        for qual in quals.iter().filter(|qual| derivable(qual).is_some()) {
            if let Some(key) = column_key(qual, |_| Some(relation)) {
                keys.push(key);
            }
        }
    }
    let pinned: Vec<(usize, usize)> = pinned(restrictions, settled);
    spanning.iter().any(|(owners, fails, _)| {
        *fails
            && (semi_joined
                || widened(owners, spanning, restrictions, &classes)
                || !linked_by_equality(&keys, &classes, owners, &pinned))
    })
}

/// Whether a relation the join conditions of `spanning` link to `owners`, through any number of others, keeps rows out by a condition the engine does not carry over to `owners`: a condition other than an equality of two plain columns that reads a relation besides `owners`, as `a.k = b.k + 0` or `b.k < d.x + 1`, or a condition of a linked relation's own in `restrictions`, as `b.k < 2` or `b.k + 0 = 1`, unless it equates a column with a constant and an equivalence class of `classes` carries that to a column of `owners`, which `implied` filters them by. PostgreSQL may join through such a relation first, so a row it keeps out never reaches the condition of `owners`.
fn widened(
    owners: &[usize],
    spanning: &[Spanning],
    restrictions: &[Vec<Bound>],
    classes: &[EquivalenceClass],
) -> bool {
    let reached: Vec<usize> = linked_relations(owners, spanning);
    let filtering = |others: &&Spanning| {
        others.2.is_none()
            && others.0.iter().any(|each| reached.contains(each))
            && others.0.iter().any(|each| !owners.contains(each))
    };
    spanning.iter().any(|others| filtering(&others))
        || reached
            .iter()
            .filter(|relation| !owners.contains(relation))
            .any(|relation| keeps_rows_out(&restrictions[*relation], *relation, (owners, classes)))
}

/// Whether a condition of `quals`, `relation`'s own, is one `carried` does not carry over to `owners`.
fn keeps_rows_out(
    quals: &[Bound],
    relation: usize,
    (owners, classes): (&[usize], &[EquivalenceClass]),
) -> bool {
    quals
        .iter()
        .any(|qual| !carried(qual, relation, (owners, classes)))
}

/// The relations `spanning`'s conditions link to `owners`, through any number of others, `owners` included.
fn linked_relations(owners: &[usize], spanning: &[Spanning]) -> Vec<usize> {
    let mut reached: Vec<usize> = owners.to_vec();
    let mut grown: bool = true;
    while grown {
        grown = false;
        for (others, ..) in spanning {
            if others.iter().any(|each| reached.contains(each)) {
                for each in others {
                    if !reached.contains(each) {
                        reached.push(*each);
                        grown = true;
                    }
                }
            }
        }
    }
    reached
}

/// Whether `qual`, a condition of `relation`'s own, is an equality `implied` carries over to `owners`: of plain columns and constants, each column in an equivalence class of `classes` that holds a column of `owners`, as `b.k = 1` beside `a.k = b.k`, or `b.k = b.m` beside `a.k = b.k` and `b.m = c.j`.
fn carried(
    qual: &Bound,
    relation: usize,
    (owners, classes): (&[usize], &[EquivalenceClass]),
) -> bool {
    let Some(sides) = derivable(qual) else {
        return false;
    };
    sides.iter().all(|side| match side.expr {
        Expr::Column(index) => reaches_owners((index, relation), owners, classes),
        _ => true,
    })
}

/// Whether the class of `classes` holding `column` holds a column of `owners`.
fn reaches_owners(column: (usize, usize), owners: &[usize], classes: &[EquivalenceClass]) -> bool {
    classes
        .iter()
        .filter(|class| class.contains(&column))
        .flatten()
        .any(|(_, each)| owners.contains(each))
}

/// The column of `qual` and its relation, as `owner` names it, on each side of an equality of two plain columns.
fn column_key(qual: &Bound, owner: impl Fn(usize) -> Option<usize>) -> Option<[(usize, usize); 2]> {
    let [left, right] = equivalence(qual)?;
    let (Expr::Column(left), Expr::Column(right)) = (&left.expr, &right.expr) else {
        return None;
    };
    Some([(*left, owner(*left)?), (*right, owner(*right)?)])
}

/// The equivalence classes `keys` form, as PostgreSQL merges equalities sharing a column: each a list of columns with their relations.
fn equivalence_classes(keys: &[[(usize, usize); 2]]) -> Vec<EquivalenceClass> {
    let mut classes: Vec<EquivalenceClass> = Vec::new();
    for key in keys {
        let (joined, apart): (Vec<EquivalenceClass>, Vec<EquivalenceClass>) = classes
            .into_iter()
            .partition(|class| shares_column(class, key));
        let mut merged: EquivalenceClass = joined.concat();
        for column in key {
            if !merged.contains(column) {
                merged.push(*column);
            }
        }
        classes = apart;
        classes.push(merged);
    }
    classes
}

/// Whether `class` holds a column of `key`.
fn shares_column(class: &[(usize, usize)], key: &[(usize, usize); 2]) -> bool {
    key.iter().any(|column| class.contains(column))
}

/// The columns of `class` that the relation `relation` holds.
fn columns_of(class: &[(usize, usize)], relation: usize) -> Vec<(usize, usize)> {
    class
        .iter()
        .copied()
        .filter(|(_, owner)| *owner == relation)
        .collect()
}

/// Whether the engine joins the two relations `owners` by every equality PostgreSQL derives between them from `classes`: at least one class reaches both, and each that does holds a column of each that a key of `keys` equates directly, two columns of one relation being equal through the equality `implied` derives between them; and no class reaching either holds a column `pinned` by one relation's own equality, from which PostgreSQL derives a condition on that relation before joining it.
fn linked_by_equality(
    keys: &[[(usize, usize); 2]],
    classes: &[EquivalenceClass],
    owners: &[usize],
    pinned: &[(usize, usize)],
) -> bool {
    let [first, second] = owners else {
        return false;
    };
    let mut reached: bool = false;
    for class in classes {
        match (
            columns_of(class, *first).as_slice(),
            columns_of(class, *second).as_slice(),
        ) {
            (ours, theirs)
                if (!ours.is_empty() || !theirs.is_empty())
                    && class.iter().any(|column| pinned.contains(column)) =>
            {
                return false;
            }
            ([], _) | (_, []) => {}
            (ours, theirs)
                if equated(ours, keys)
                    && equated(theirs, keys)
                    && ours.iter().any(|one| keyed_to(keys, *one, theirs)) =>
            {
                reached = true;
            }
            _ => return false,
        }
    }
    reached
}

/// Whether a key of `keys` equates `one` with a column of `theirs` directly.
fn keyed_to(keys: &[[(usize, usize); 2]], one: (usize, usize), theirs: &[(usize, usize)]) -> bool {
    theirs
        .iter()
        .any(|other| keys.contains(&[one, *other]) || keys.contains(&[*other, one]))
}

/// Whether `keys` equate every column of `columns`, each of one relation, so they hold one value in each row that reaches a join.
fn equated(columns: &[(usize, usize)], keys: &[[(usize, usize); 2]]) -> bool {
    let within: Vec<[(usize, usize); 2]> = keys
        .iter()
        .copied()
        .filter(|[left, right]| columns.contains(left) && columns.contains(right))
        .collect();
    match columns {
        [] | [_] => true,
        _ => {
            matches!(equivalence_classes(&within).as_slice(), [class] if class.len() == columns.len())
        }
    }
}

/// Whether `qual`, a condition of a `WHERE` or join `AND` list, is one PostgreSQL 17's `pull_up_sublinks` turns into a semi-join or anti-join whose order, method and join-filter order its costs choose: an `IN` or `= ANY` over a subquery comparing a value read from the row, as `convert_ANY_sublink_to_join` turns it whether or not the subquery reads the row; or an `EXISTS` or `NOT EXISTS` over a subquery reading the row, as `convert_EXISTS_sublink_to_join` turns it.
fn semi_join(qual: &Bound) -> bool {
    pulled_up_sublink(qual).is_some()
}

/// The subquery of `qual`, a condition of a `WHERE` or join `AND` list, that PostgreSQL's `pull_up_sublinks` may pull up into a join, where its planner folds the subquery's expressions with the query's own: an `IN` or `= ANY` it turns into a semi-join, or an `EXISTS` or `NOT EXISTS` reading the query's columns.
fn pulled_up_sublink(qual: &Bound) -> Option<&Sublink> {
    match &qual.expr {
        Expr::Sublink(sublink)
            if !sublink.kept
                && sublink.kind == SublinkKind::Any
                && sublink.left.as_ref().is_some_and(|left| {
                    (sublink.reads_row || !left.columns().is_empty()) && !left.volatile()
                }) =>
        {
            Some(sublink)
        }
        Expr::Not(inner) => correlated_exists(inner),
        _ => correlated_exists(qual),
    }
}

/// The equalities between the query's columns that PostgreSQL 17 derives from `qual`, a semi-join `pull_up_sublinks` makes, when the engine sees every equality it hides: an `EXISTS`, or an `IN` whose value is a plain column, over one relation whose output and every condition are plain columns, each condition equating one of its columns with one of the query's. Its equalities then join the query's equivalence classes, as `b.k = a.k AND b.k = c.k` gives `a.k = c.k`; each holds on every row the semi-join keeps, so adding it changes no answer. `None` for any other condition, such as a `NOT EXISTS`, whose anti-join keeps rows its equalities do not hold on.
fn semi_join_equalities(qual: &Bound) -> Option<Vec<Bound>> {
    let sublink: &Sublink = pulled_up_sublink(qual)?;
    if matches!(qual.expr, Expr::Not(_)) {
        return None;
    }
    let (output, input) = match &sublink.query.plan {
        Plan::Project(input, output) => (output.as_slice(), input.as_ref()),
        plan => (&[][..], plan),
    };
    let Plan::Filter(base, conditions) = input else {
        return None;
    };
    if !matches!(base.as_ref(), Plan::Values(_) | Plan::Table(_)) {
        return None;
    }
    let outer = |side: &Bound| match side.expr {
        Expr::Outer(index) => sublink
            .args
            .get(index)
            .filter(|arg| matches!(arg.expr, Expr::Column(_))),
        _ => None,
    };
    let mut pairs: Vec<(usize, &Bound)> = Vec::new();
    for condition in conditions {
        let [left, right] = equivalence(condition)?;
        let pair = match (&left.expr, &right.expr) {
            (Expr::Column(inner), _) => (*inner, outer(right)?),
            (_, Expr::Column(inner)) => (*inner, outer(left)?),
            _ => return None,
        };
        one_family(left.sql_type, right.sql_type).then_some(())?;
        pairs.push(pair);
    }
    if sublink.kind == SublinkKind::Any {
        let left: &Bound = sublink
            .left
            .as_ref()
            .filter(|left| matches!(left.expr, Expr::Column(_)))?;
        let [
            Bound {
                expr: Expr::Column(inner),
                sql_type,
            },
        ] = output
        else {
            return None;
        };
        one_family(left.sql_type, *sql_type).then_some(())?;
        pairs.push((*inner, left));
    }
    Some(outer_equalities(&pairs, qual.sql_type))
}

/// The conditions PostgreSQL 17 leaves of `qual`, a semi-join `pull_up_sublinks` makes from an `EXISTS` or `IN` over a subquery reading only a single row of expressions reading nothing of the query around it, no `FROM` or a single-row `VALUES` (a function in `FROM` over the outer row binds alike, but PostgreSQL leaves it a relation): `pull_up_simple_values` replaces its columns with the row's expressions, and `remove_useless_result_rtes` then drops the semi-join, leaving the subquery's conditions, and an `IN`'s comparison, as conditions of the query's own relations, which its planner orders by cost with theirs. So `EXISTS (SELECT 1 FROM (VALUES (7)) b(k) WHERE b.k = a.x)` is `7 = a.x`. Each holds exactly where the semi-join keeps the row. `None` for any other condition, a `NOT EXISTS` among them, whose anti-join PostgreSQL keeps.
fn one_row_semi_join(qual: &Bound) -> Option<Vec<Bound>> {
    let sublink: &Sublink = pulled_up_sublink(qual)?;
    if matches!(qual.expr, Expr::Not(_)) {
        return None;
    }
    let (output, input) = match &sublink.query.plan {
        Plan::Project(input, output) => (output.as_slice(), input.as_ref()),
        plan => (&[][..], plan),
    };
    let (base, conditions) = match input {
        Plan::Filter(base, conditions) | Plan::Gate(base, conditions) => {
            (base.as_ref(), conditions.as_slice())
        }
        base => (base, &[][..]),
    };
    let row: &[Bound] = match base {
        Plan::OneRow => &[],
        Plan::Values(rows) => match rows.as_slice() {
            [row] => row,
            _ => return None,
        },
        _ => return None,
    };
    let read: Vec<&Bound> = conditions.iter().chain(output).collect();
    let alike = |bound: &&Bound| {
        bound.descendants().iter().all(|each| match each.expr {
            Expr::Column(index) => row
                .get(index)
                .is_some_and(|value| value.sql_type == each.sql_type),
            Expr::Sublink(_) => false,
            _ => !each.volatile(),
        })
    };
    let constant = |value: &Bound| {
        value.descendants().iter().all(|each| {
            !each.volatile()
                && !matches!(
                    each.expr,
                    Expr::Column(_) | Expr::Outer(_) | Expr::Sublink(_)
                )
        })
    };
    if !row.iter().all(constant) || !read.iter().all(alike) {
        return None;
    }
    let mut kept: Vec<Bound> = conditions
        .iter()
        .map(|condition| inlined(condition, row, &sublink.args))
        .collect();
    if sublink.kind == SublinkKind::Any {
        let (Some(left), Some(test), [value]) = (&sublink.left, &sublink.test, output) else {
            return None;
        };
        let value: Bound = inlined(value, row, &sublink.args);
        kept.push(inlined(test, &[left.clone(), value], &[]));
    }
    Some(kept)
}

/// `quals`, one `AND` list, with each semi-join over a single row replaced by the conditions `one_row_semi_join` leaves of it.
fn one_row_semi_joins_inlined(quals: Vec<Bound>) -> Vec<Bound> {
    quals
        .into_iter()
        .flat_map(|qual| one_row_semi_join(&qual).unwrap_or_else(|| vec![qual]))
        .collect()
}

/// `bound` with each column it reads replaced by that column of `row`, and each expression of the query around it it reads by that one of `args`.
fn inlined(bound: &Bound, row: &[Bound], args: &[Bound]) -> Bound {
    match bound.expr {
        Expr::Column(index) => row[index].clone(),
        Expr::Outer(index) => args[index].clone(),
        _ => bound.mapped(&|child| inlined(child, row, args)),
    }
}

/// `quals` and the equalities `semi_join_equalities` derives from each semi-join among them, and whether one hides equalities it cannot see. A semi-join also counts as hiding them beside another condition holding a subquery and something that can fail, such as `(EXISTS (...) AND 10/x <> 0) OR false`, whose terms PostgreSQL orders by cost once it folds the boolean, which the engine does not yet follow.
fn with_semi_join_equalities(mut quals: Vec<Bound>) -> (Vec<Bound>, bool) {
    let semi_joined: Vec<Option<Vec<Bound>>> = quals
        .iter()
        .filter(|qual| semi_join(qual))
        .map(semi_join_equalities)
        .collect();
    let folded_subquery: bool = quals
        .iter()
        .any(|qual| !semi_join(qual) && has_sublink(qual) && fallible(qual));
    let hidden: bool = semi_joined
        .iter()
        .any(|derived| derived.is_none() || folded_subquery);
    quals.extend(semi_joined.into_iter().flatten().flatten());
    (quals, hidden)
}

/// An equality of each two of the query's columns `pairs` equate with one column of a subquery's relation, the first with each later one, typed `truth`.
fn outer_equalities(pairs: &[(usize, &Bound)], truth: SqlType) -> Vec<Bound> {
    let mut equalities: Vec<Bound> = Vec::new();
    for (at, (inner, first)) in pairs.iter().enumerate() {
        if pairs[..at].iter().any(|(earlier, _)| earlier == inner) {
            continue;
        }
        for (_, other) in pairs[at + 1..].iter().filter(|(each, _)| each == inner) {
            if first != other {
                equalities.push(Bound {
                    expr: Expr::Call(Op::Equal, vec![(*first).clone(), (*other).clone()]),
                    sql_type: truth,
                });
            }
        }
    }
    equalities
}

/// The subquery of `bound` when it is an `EXISTS` reading the query's columns, or reading its row as written where PostgreSQL pulls it up (`Sublink::reads_row`).
fn correlated_exists(bound: &Bound) -> Option<&Sublink> {
    match &bound.expr {
        Expr::Sublink(sublink)
            if !sublink.kept
                && sublink.kind == SublinkKind::Exists
                && (sublink.reads_row || !sublink.args.is_empty()) =>
        {
            Some(sublink)
        }
        _ => None,
    }
}

/// Whether some step of `plan` computes an expression that can fail, each over its input's rows as `column_spans` bounds their integer columns, so `idx.ord + 1` over the subscripts of an `int2vector` cannot overflow. A step's comparisons read two values and compute no arithmetic, so the spans change nothing for them.
pub(crate) fn can_fail(plan: &Plan) -> bool {
    let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    let spans: Vec<Option<(i128, i128)>> = match plan {
        Plan::Project(input, _)
        | Plan::Filter(input, _)
        | Plan::Aggregate(input, ..)
        | Plan::Window(input, _) => column_spans(input),
        Plan::SetExpand(expansion) => column_spans(&expansion.input),
        Plan::OuterJoin(..) => column_spans(plan),
        _ => Vec::new(),
    };
    own.into_iter()
        .any(|each: &Bound| fallible_over(each, &spans))
        || inputs.into_iter().any(can_fail)
}

/// Whether `plan`, a subquery's, ends with `LIMIT` or `OFFSET`, into which PostgreSQL pushes no outer condition.
fn limited(plan: &Plan) -> bool {
    match plan {
        Plan::Limit(..) => true,
        Plan::Subquery(query, _) => limited(&query.plan),
        Plan::Project(input, _) | Plan::Sort(input, _) | Plan::Unique(input, _) => limited(input),
        _ => false,
    }
}

/// The two sides of `qual` when PostgreSQL takes it into an equivalence class: an `=` of two different expressions that call no volatile function. Its planner re-adds such a condition after a relation's other conditions, and derives new ones when two share a side.
pub(crate) fn equivalence(qual: &Bound) -> Option<[&Bound; 2]> {
    match &qual.expr {
        Expr::Call(Op::Equal, args) => match args.as_slice() {
            [left, right] if left != right && !left.volatile() && !right.volatile() => {
                Some([left, right])
            }
            _ => None,
        },
        _ => None,
    }
}

/// `quals` in the order PostgreSQL's `order_qual_clauses` gives them: by cost, the cheapest first, keeping the written order among equal costs.
pub(crate) fn by_cost(mut quals: Vec<Bound>) -> Vec<Bound> {
    quals.sort_by_key(qual_cost);
    quals
}

/// `quals`, conditions of one relation or of one join, as PostgreSQL 17 applies them: the semi-joins and anti-joins `pull_up_sublinks` pulls up (`semi_join`) after every other condition, since those filter the relation's scan or the join the semi-join needs before it, each group `by_cost`. So in `a.x IN (SELECT ...) AND 10 / a.w > 0` the division is computed on every row of `a`, whatever the `IN` keeps.
fn semi_joins_last(quals: Vec<Bound>) -> Vec<Bound> {
    let (semi_joins, others): (Vec<Bound>, Vec<Bound>) = quals.into_iter().partition(semi_join);
    [by_cost(others), by_cost(semi_joins)].concat()
}

/// `query`'s output columns at `unused`, which no outer expression reads, replaced with NULL, as `remove_unused_subquery_outputs` drops them, so they are neither folded nor computed; columns it sorts or groups by, and volatile ones, are kept. The subqueries it plans apart then drop the columns it no longer reads, as PostgreSQL plans them after it.
fn pruned(mut query: BoundQuery, unused: &[usize]) -> BoundQuery {
    let dropped: Vec<usize> = query
        .prunable
        .iter()
        .copied()
        .filter(|index| unused.contains(index))
        .collect();
    let null = |target: &Bound| Bound {
        expr: Expr::Constant(Value::Null),
        sql_type: target.sql_type,
    };
    for index in &dropped {
        if let Some(target) = query.folds.targets.get(*index)
            && !target.volatile()
        {
            query.folds.targets[*index] = null(target);
        }
    }
    if let Some((targets, input)) = query.plan.select_mut(query.trimmed) {
        for index in &dropped {
            if !targets[*index].volatile() {
                targets[*index] = null(&targets[*index]);
            }
        }
        let read: Vec<usize> = targets.iter().flat_map(Bound::columns).collect();
        *input = pruned_apart(std::mem::replace(input, Plan::OneRow), 0, &read);
    }
    query
}

/// An outer join's side `plan`, whose columns start at `offset`, its projected columns `read` does not hold replaced with NULL and the subqueries it plans apart pruned of what they no longer compute.
fn pruned_side(plan: Plan, offset: usize, read: &[usize]) -> Plan {
    match plan {
        Plan::Project(input, mut targets) => {
            for (index, target) in targets.iter_mut().enumerate() {
                if !read.contains(&(offset + index)) && !target.volatile() {
                    *target = Bound {
                        expr: Expr::Constant(Value::Null),
                        sql_type: target.sql_type,
                    };
                }
            }
            let read: Vec<usize> = targets.iter().flat_map(Bound::columns).collect();
            Plan::Project(Box::new(pruned_apart(*input, 0, &read)), targets)
        }
        other => pruned_apart(other, offset, read),
    }
}

/// `plan`, whose columns start at `offset`, with each subquery planned apart it joins pruned of the columns neither `read` nor any condition above it reads.
fn pruned_apart(plan: Plan, offset: usize, read: &[usize]) -> Plan {
    match plan {
        Plan::Product(left, right) => {
            let width: usize = left.width();
            Plan::Product(
                Box::new(pruned_apart(*left, offset, read)),
                Box::new(pruned_apart(*right, offset + width, read)),
            )
        }
        Plan::Filter(input, quals) => {
            let mut read: Vec<usize> = read.to_vec();
            read.extend(
                quals
                    .iter()
                    .flat_map(Bound::columns)
                    .map(|column| offset + column),
            );
            Plan::Filter(Box::new(pruned_apart(*input, offset, &read)), quals)
        }
        Plan::Gate(input, quals) => Plan::Gate(Box::new(pruned_apart(*input, offset, read)), quals),
        Plan::OuterJoin(side, left, right, on) => {
            let width: usize = left.width();
            let mut read: Vec<usize> = read.to_vec();
            read.extend(
                on.iter()
                    .flat_map(Bound::columns)
                    .map(|column| offset + column),
            );
            Plan::OuterJoin(
                side,
                Box::new(pruned_side(*left, offset, &read)),
                Box::new(pruned_side(*right, offset + width, &read)),
                on,
            )
        }
        Plan::Subquery(query, excluded_by) => {
            let unused: Vec<usize> = (0..query.types.len())
                .filter(|local| !read.contains(&(offset + local)))
                .collect();
            Plan::Subquery(Box::new(pruned(*query, &unused)), excluded_by)
        }
        Plan::Aggregate(input, groups, comparisons, mut aggregates) => {
            let width: usize = groups.len();
            for (index, aggregate) in aggregates.iter_mut().enumerate() {
                if !read.contains(&(offset + width + index)) {
                    *aggregate = Aggregate {
                        function: AggregateFunction::CountRows,
                        args: Vec::new(),
                        distinct: false,
                        filter: None,
                        order_exprs: Vec::new(),
                        order: Vec::new(),
                        comparisons: Vec::new(),
                    };
                }
            }
            let mut read: Vec<usize> = groups.iter().flat_map(Bound::columns).collect();
            read.extend(
                aggregates
                    .iter()
                    .flat_map(Aggregate::expressions)
                    .flat_map(Bound::columns),
            );
            Plan::Aggregate(
                Box::new(pruned_apart(*input, 0, &read)),
                groups,
                comparisons,
                aggregates,
            )
        }
        Plan::SetExpand(mut expansion) => {
            let mut read: Vec<usize> = read.to_vec();
            read.extend(
                expansion
                    .calls
                    .iter()
                    .flat_map(Bound::columns)
                    .map(|column| offset + column),
            );
            let input: Plan = std::mem::replace(&mut expansion.input, Plan::OneRow);
            expansion.input = pruned_apart(input, offset, &read);
            Plan::SetExpand(expansion)
        }
        other => other,
    }
}

impl Binder<'_> {
    /// The relations of a `FROM` clause joined by commas, the last joined by `joins` first, flattened; an alias two relations share is refused.
    pub(crate) fn bind_from(
        &mut self,
        items: &[Expression],
        joins: &[Join],
    ) -> Result<Flat, Unbound> {
        let mut flat: Flat = Flat::default();
        for (position, item) in items.iter().enumerate() {
            let piece: Flat = self.bind_from_item(item)?;
            let piece: Flat = match position + 1 == items.len() {
                true => self.bind_joins(piece, joins)?,
                false => piece,
            };
            let named = |column: &ScopeColumn| column.relation.clone();
            let seen: Vec<Option<String>> = flat.scope.iter().map(named).collect();
            if piece
                .scope
                .iter()
                .map(named)
                .any(|relation| relation.is_some() && seen.contains(&relation))
            {
                return Err(Unbound::Unsupported);
            }
            flat = joined(flat, piece);
        }
        Ok(flat)
    }

    /// One relation of a `FROM` clause, flattened: a derived table or `VALUES` under its alias, a common table expression in reach, a table `relations` holds, or a set-returning function; anything else is `Unsupported`.
    pub(crate) fn bind_from_item(&mut self, expression: &Expression) -> Result<Flat, Unbound> {
        match expression {
            Expression::JoinedTable(table)
                if table.alias.is_none() && table.lateral_views.is_empty() =>
            {
                let left: Flat = self.bind_from_item(&table.left)?;
                self.bind_joins(left, &table.joins)
            }
            Expression::Paren(paren) if matches!(paren.this, Expression::JoinedTable(_)) => {
                self.bind_from_item(&paren.this)
            }
            Expression::Subquery(subquery)
                if !subquery.lateral
                    && subquery.order_by.is_none()
                    && subquery.limit.is_none()
                    && subquery.offset.is_none()
                    && subquery.distribute_by.is_none()
                    && subquery.sort_by.is_none()
                    && subquery.cluster_by.is_none()
                    && subquery.table_sample.is_none() =>
            {
                let relation: Option<String> = subquery.alias.as_ref().map(identifier_name);
                let aliases: Vec<String> = subquery
                    .column_aliases
                    .iter()
                    .map(identifier_name)
                    .collect();
                self.derived(&subquery.this, relation, &aliases)
            }
            Expression::Values(values) => {
                let relation: Option<String> = values.alias.as_ref().map(identifier_name);
                let aliases: Vec<String> =
                    values.column_aliases.iter().map(identifier_name).collect();
                self.bind_values_item(values, relation, &aliases)
            }
            Expression::Table(table) if plain_table(table) => self.bind_table_item(table),
            Expression::Function(function) => self.bind_function_item(function, None, &[]),
            Expression::Alias(alias) => match &alias.this {
                Expression::Function(function) => {
                    self.bind_function_item(function, Some(&alias.alias), &alias.column_aliases)
                }
                _ => Err(Unbound::Unsupported),
            },
            _ => Err(Unbound::Unsupported),
        }
    }

    /// A subquery read under `relation` with its columns renamed by `aliases`: pulled up when PostgreSQL pulls it up, else a base relation of its own rows.
    pub(crate) fn derived(
        &mut self,
        query: &Expression,
        relation: Option<String>,
        aliases: &[String],
    ) -> Result<Flat, Unbound> {
        let outer: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
        let flat: Result<Flat, Unbound> = match query {
            Expression::Paren(paren) => self.derived(&paren.this, relation.clone(), aliases),
            Expression::Values(values) => self.bind_values_item(values, relation.clone(), aliases),
            Expression::Select(select) if simple_select(select) => {
                self.pulled_select(select, relation.clone(), aliases)
            }
            _ => self
                .bind_query(query, true)
                .and_then(|bound| based(Source::Subquery, bound, relation.clone(), aliases)),
        };
        self.scope = outer;
        flat
    }

    /// A simple `SELECT` pulled up: its relations, conditions and `VALUES` lists join the query's, and its output columns become the expressions they compute; one whose output calls a volatile, window or set-returning function or an aggregate is planned apart instead, as PostgreSQL plans it.
    fn pulled_select(
        &mut self,
        select: &Select,
        relation: Option<String>,
        aliases: &[String],
    ) -> Result<Flat, Unbound> {
        let outer = std::mem::take(&mut self.named_windows);
        let body = self.bind_select_body(select, true);
        let (flat, names, targets) = match body {
            Ok(body) => body,
            Err(failure) => {
                self.named_windows = outer;
                return Err(failure);
            }
        };
        if flat.grouping.is_some()
            || targets
                .iter()
                .any(|each| each.volatile() || calls_window(each) || returns_set(each))
        {
            let bound = self.finish_select(select, flat, names, targets);
            self.named_windows = outer;
            return based(Source::Subquery, bound?, relation, aliases);
        }
        self.named_windows = outer;
        let label: &str = relation.as_deref().unwrap_or("unnamed_subquery");
        let names: Vec<String> = renamed_names(names, aliases, label)?;
        Ok(Flat {
            scope: names
                .into_iter()
                .zip(targets)
                .map(|(name, expr)| ScopeColumn {
                    schema: None,
                    relation: relation.clone(),
                    name,
                    expr,
                    readable: true,
                    qualified_only: false,
                    merged: false,
                    row_type: None,
                })
                .collect(),
            ..flat
        })
    }

    /// `VALUES` read under `relation`: one row of no volatile function pulled up as the expressions it lists, as `is_simple_values` lets PostgreSQL pull it up; more rows a base relation, its lists folded whole.
    fn bind_values_item(
        &mut self,
        values: &Values,
        relation: Option<String>,
        aliases: &[String],
    ) -> Result<Flat, Unbound> {
        let mut bound: BoundQuery = self.bind_values(values)?;
        let label: &str = relation.as_deref().unwrap_or("unnamed_subquery");
        let names: Vec<String> = renamed_names(bound.names.clone(), aliases, label)?;
        let single: Option<Vec<Bound>> = match &bound.plan {
            Plan::Values(rows) if rows.len() == 1 && !rows[0].iter().any(Bound::volatile) => {
                Some(rows[0].clone())
            }
            _ => None,
        };
        if let Some(row) = single {
            return Ok(Flat {
                bases: vec![Base {
                    source: Source::OneRow,
                    width: 0,
                }],
                scope: names
                    .into_iter()
                    .zip(row)
                    .map(|(name, expr)| ScopeColumn {
                        schema: None,
                        relation: relation.clone(),
                        name,
                        expr,
                        readable: true,
                        qualified_only: false,
                        merged: false,
                        row_type: None,
                    })
                    .collect(),
                quals: Vec::new(),
                values: Vec::new(),
                folded: Vec::new(),
                grouping: None,
            });
        }
        let Plan::Values(rows) = std::mem::replace(&mut bound.plan, Plan::OneRow) else {
            return Err(Unbound::Unsupported);
        };
        let values: Vec<Vec<Bound>> = std::mem::take(&mut bound.folds.values);
        let scope: Vec<ScopeColumn> = names
            .into_iter()
            .zip(&bound.types)
            .enumerate()
            .map(|(index, (name, sql_type))| ScopeColumn {
                schema: None,
                relation: relation.clone(),
                name,
                expr: column(index, *sql_type),
                readable: true,
                qualified_only: false,
                merged: false,
                row_type: None,
            })
            .collect();
        Ok(Flat {
            bases: vec![Base {
                width: bound.types.len(),
                source: Source::Values(rows),
            }],
            scope,
            quals: Vec::new(),
            values,
            folded: Vec::new(),
            grouping: None,
        })
    }

    /// The relation `table` names: a common table expression in reach when it names no schema, inlined where PostgreSQL inlines it and counted as one more reference, else the table `relations` holds; `Unsupported` for none. A table named without an alias is read by names qualified by its schema too, the one written or, unwritten, `pg_catalog` when that is where `relations` finds it, as PostgreSQL's `refnameNamespaceItem` matches a schema-qualified name by the relation it names.
    fn bind_table_item(&mut self, table: &TableRef) -> Result<Flat, Unbound> {
        let name: String = identifier_name(&table.name);
        let relation: Option<String> =
            Some(identifier_name(table.alias.as_ref().unwrap_or(&table.name)));
        let aliases: Vec<String> = table.column_aliases.iter().map(identifier_name).collect();
        let schema: Option<String> = table.schema.as_ref().map(identifier_name);
        let found: Option<usize> = match schema {
            Some(_) => None,
            None => self.ctes.iter().rposition(|cte| cte.name == name),
        };
        if let Some(position) = found {
            if self.ctes[position].role == CteRole::Later {
                return Err(Unbound::Unsupported);
            }
            self.ctes[position].references += 1;
            let cte = self.ctes[position].clone();
            if !cte.inline {
                return based(Source::Materialized, cte.query, relation, &aliases);
            }
            let hidden = self.ctes.split_off(cte.reach);
            let names: Vec<String> = match aliases.is_empty() {
                true => cte.columns.clone(),
                false => aliases,
            };
            let flat: Result<Flat, Unbound> = self.derived(&cte.definition, relation, &names);
            self.ctes.extend(hidden);
            return flat;
        }
        let Some(held) = self.relations.relation(schema.as_deref(), &name) else {
            return match self.relations.view(schema.as_deref(), &name) {
                Some(view) => {
                    self.view_item(view, relation, &table.column_aliases, table.alias.is_none())
                }
                None => Err(Unbound::Unsupported),
            };
        };
        let row_type: Option<String> = match schema.as_deref() {
            None | Some(PG_CATALOG) => Some(name.clone()),
            Some(_) => None,
        };
        let qualifier: Option<String> = match (&table.alias, schema) {
            (Some(_), _) => None,
            (None, Some(schema)) => Some(schema),
            (None, None) => self
                .relations
                .relation(Some(PG_CATALOG), &name)
                .filter(|catalog| Arc::ptr_eq(catalog, &held))
                .map(|_| PG_CATALOG.to_owned()),
        };
        let label: &str = relation.as_deref().unwrap_or(&name);
        let names: Vec<String> = renamed_names(
            held.columns.iter().map(|(name, _)| name.clone()).collect(),
            &aliases,
            label,
        )?;
        let scope: Vec<ScopeColumn> = names
            .into_iter()
            .zip(&held.columns)
            .enumerate()
            .map(|(index, (name, (_, sql_type)))| ScopeColumn {
                schema: qualifier.clone(),
                relation: relation.clone(),
                name,
                expr: column(index, sql_type.unwrap_or(plain(PgType::Text))),
                readable: sql_type.is_some(),
                qualified_only: false,
                merged: false,
                row_type: row_type.clone(),
            })
            .collect();
        Ok(Flat {
            bases: vec![Base {
                width: held.columns.len(),
                source: Source::Table(held),
            }],
            scope,
            quals: Vec::new(),
            values: Vec::new(),
            folded: Vec::new(),
            grouping: None,
        })
    }

    /// Records how joining `flat`'s relations risks computing rows PostgreSQL would not: a pulled-up subquery whose folds can fail, or two conditions with correlated subqueries when one can fail, which PostgreSQL orders by their plans' costs, refuses the statement; output columns in `reads` that can fail set `cut_risk` when the rows are not `sorted`.
    fn note_join_risks(&mut self, flat: &Flat, reads: &[Bound], sorted: bool) {
        if flat
            .quals
            .iter()
            .flatten()
            .filter_map(pulled_up_sublink)
            .any(|sublink| folds_can_fail(&sublink.query))
        {
            self.declined = true;
        }
        let correlated: Vec<&Bound> = flat
            .quals
            .iter()
            .flatten()
            .filter(|qual| reads_outer_subquery(qual))
            .collect();
        if correlated.len() > 1 && correlated.iter().any(|qual| fallible(qual)) {
            self.declined = true;
        }
        let semi_joined: bool = flat.quals.iter().flatten().any(semi_join);
        let joined: bool = joins_rows(flat) || semi_joined;
        if semi_joined && !sorted {
            self.cut_risk = true;
        }
        if joined && !sorted && reads.iter().any(fallible) {
            self.cut_risk = true;
        }
    }

    /// The plan reading `flat`, whose query reads `reads`: each base relation's unused subquery outputs dropped, each condition applied once every relation it reads is joined, those reading none once before any row, every list in the order of its costs with the semi-joins PostgreSQL pulls up after its other conditions (`semi_joins_last`), a relation's equalities after its other conditions as PostgreSQL's equivalence classes re-add them; two equalities sharing a side, from which PostgreSQL derives other conditions selecting the same rows, make the statement are refused when a side can fail, as does a cross product of more than `MAX_PRODUCT_ROWS` rows with a relation no join condition reads, or with one no condition links to the relations before it in the engine's order, since such a product grows as the product of its sides' rows. When it joins two relations or more, a semi-join PostgreSQL pulls up from an `EXISTS` or `IN` counting as a join, a condition or a relation that can fail raises its error on the first failing row in the engine's own join order, one of the orders PostgreSQL's cost-based planner may pick; among three relations or more, a semi-join PostgreSQL pulls up counted as one, a condition that can fail reading several of them is refused unless the engine joins those relations by every equality PostgreSQL derives between them from its equivalence classes of plain column equalities, since PostgreSQL may derive one through another relation and never form the pairs the engine would compute; an output column that can fail is computed for every joined row unless a row limit stops the rows early when `sorted` is false, which `cut_risk` records. A condition PostgreSQL would push into a subquery planned apart, one without `LIMIT` or `OFFSET`, refuses the statement when the condition or the subquery can fail, since the engine applies it above the subquery; so does an unread column of a `UNION ALL` subquery that may compute something, which PostgreSQL pulls up and never computes. When that subquery is the only relation but for single rows PostgreSQL removes, its folds are skipped if the conditions prove it empty, as `relation_excluded_by_constraints` does before PostgreSQL plans it.
    pub(crate) fn input_plan(
        &mut self,
        flat: Flat,
        reads: &[Bound],
        sorted: bool,
    ) -> Result<Plan, Unbound> {
        let mut flat: Flat = Flat {
            quals: flat
                .quals
                .into_iter()
                .map(one_row_semi_joins_inlined)
                .collect(),
            ..flat
        };
        let mut starts: Vec<usize> = Vec::with_capacity(flat.bases.len());
        let mut end: usize = 0;
        for base in &flat.bases {
            starts.push(end);
            end += base.width;
        }
        let owner = |index: usize| starts.iter().rposition(|start| *start <= index);
        let (mut quals, hidden): (Vec<Bound>, bool) =
            with_semi_join_equalities(flat.quals.concat());
        let never: bool = quals.iter().any(|qual| folds_false(qual, &self.session));
        let mut settled: Vec<usize> = Vec::new();
        let mut contradictions: Vec<Bound> = Vec::new();
        if joins_rows(&flat) {
            let found: Implied = implied(&quals, &owner);
            let inputs: Inputs = Inputs {
                parameters: &[],
                row: &[],
                sublinks: None,
            };
            contradictions = found
                .derived
                .iter()
                .filter(|qual| {
                    qual.columns().is_empty()
                        && matches!(
                            evaluate(qual, &inputs, &self.session),
                            Ok(Value::Bool(false))
                        )
                })
                .cloned()
                .collect();
            settled = found.settled;
            quals.extend(found.derived);
        }
        let read: Vec<usize> = reads
            .iter()
            .chain(&quals)
            .flat_map(Bound::columns)
            .collect();
        let types: Vec<Option<SqlType>> = column_types(reads.iter().chain(&quals), end);
        let Placed {
            gate,
            restrictions,
            last,
            linking,
            spanning,
        } = self.placed_below_outer_joins(quals, &mut flat.bases, &starts, &owner);
        let sides: Vec<&Bound> = restrictions
            .iter()
            .flatten()
            .chain(linking.iter().map(|(_, qual)| qual))
            .chain(&last)
            .filter_map(equivalence)
            .flatten()
            .filter(|side| !side.columns().is_empty())
            .collect();
        if contradictions.is_empty() {
            if sides
                .iter()
                .enumerate()
                .any(|(index, side)| sides[..index].contains(side))
                && sides.iter().any(|side| fallible(side))
            {
                self.declined = true;
            }
            self.note_unlinked_failing(&flat, &spanning, (&restrictions, &settled), hidden);
        }
        let rows: Vec<usize> = flat
            .bases
            .iter()
            .zip(&starts)
            .zip(&restrictions)
            .map(|((base, start), restriction)| restricted_rows(base, *start, restriction))
            .collect();
        let (order, moved_starts, mut joins) = self.join_order(&flat.bases, &rows, linking, last);
        let reordered: bool = order.iter().enumerate().any(|(at, index)| at != *index);
        let moved = |column: usize| {
            owner(column).map_or(column, |relation| {
                moved_starts[relation] + column - starts[relation]
            })
        };
        let lone: bool = flat
            .bases
            .iter()
            .filter(|base| !matches!(base.source, Source::OneRow))
            .count()
            == 1;
        self.note_join_risks(&flat, reads, sorted);
        let excluded_by: Vec<Vec<Bound>> = flat.quals.clone();
        let mut plan: Option<Plan> = None;
        let mut bases: Vec<Option<Base>> = flat.bases.into_iter().map(Some).collect();
        for (at, index) in order.iter().copied().enumerate() {
            let Some(base) = bases[index].take() else {
                continue;
            };
            let start: usize = starts[index];
            let base: Base = match base.source {
                Source::Subquery(query) => {
                    let unused: Vec<usize> = (0..base.width)
                        .filter(|local| !read.contains(&(start + local)))
                        .collect();
                    let union_all: bool = matches!(
                        query.plan,
                        Plan::SetOperation(SetOperation::Union { all: true }, ..)
                    );
                    if union_all && !unused.is_empty() && can_fail(&query.plan) {
                        self.declined = true;
                    }
                    Base {
                        source: Source::Subquery(pruned(query, &unused)),
                        ..base
                    }
                }
                _ => base,
            };
            let base: Base = match base.source {
                Source::View(view) if never => Base {
                    source: Source::Values(vec![null_row(&view)]),
                    width: base.width,
                },
                source => Base { source, ..base },
            };
            let volatile_cte: bool = matches!(&base.source, Source::Materialized(query)
                if query.plan.expressions().into_iter().any(Bound::volatile));
            let subquery: bool = matches!(base.source, Source::Subquery(_));
            let local_read: Vec<usize> = (0..base.width)
                .filter(|local| read.contains(&(start + local)))
                .collect();
            let mut rows: Plan = self.base_plan(
                base,
                &local_read,
                lone && excluded_by.iter().all(Vec::is_empty),
            )?;
            if volatile_cte {
                self.declined = true;
            }
            if let (true, Plan::Subquery(_, conditions)) = (lone, &mut rows) {
                conditions.clone_from(&excluded_by);
            }
            let local = |column: usize| column - start;
            let windows: Option<Vec<(bool, bool)>> = match &rows {
                Plan::Subquery(query, _) => window_outputs(&query.plan),
                _ => None,
            };
            let reads_all = |qual: &Bound, test: &dyn Fn((bool, bool)) -> bool| {
                windows.as_ref().is_none_or(|outputs| {
                    qual.columns()
                        .iter()
                        .all(|column| test(outputs[local(*column)]))
                })
            };
            let pushed: bool = subquery
                && !limited(&rows)
                && restrictions[index]
                    .iter()
                    .any(|qual| !qual.volatile() && reads_all(qual, &|(key, _)| key));
            let run_condition: bool = restrictions[index]
                .iter()
                .any(|qual| !reads_all(qual, &|(_, result)| !result));
            if (pushed || run_condition)
                && (can_fail(&rows) || restrictions[index].iter().any(fallible))
            {
                self.declined = true;
            }
            let (equalities, others): (Vec<&Bound>, Vec<&Bound>) = restrictions[index]
                .iter()
                .partition(|qual| equivalence(qual).is_some());
            let restriction: Vec<Bound> = others
                .into_iter()
                .chain(equalities)
                .map(|qual| qual.reindexed(&local))
                .collect();
            let rows: Plan = match restriction.is_empty() {
                true => rows,
                false => Plan::Filter(Box::new(rows), semi_joins_last(restriction)),
            };
            let joined: Plan = match plan.take() {
                None => rows,
                Some(left) => Plan::Product(Box::new(left), Box::new(rows)),
            };
            let joins: Vec<Bound> = std::mem::take(&mut joins[at])
                .into_iter()
                .map(|qual| match reordered {
                    true => qual.reindexed(&moved),
                    false => qual,
                })
                .collect();
            plan = Some(match joins.is_empty() {
                true => joined,
                false => Plan::Filter(Box::new(joined), semi_joins_last(joins)),
            });
        }
        let plan: Plan = plan.unwrap_or(Plan::OneRow);
        let plan: Plan = match reordered {
            false => plan,
            true => Plan::Project(Box::new(plan), restored(&types, &moved)),
        };
        let plan: Plan = match gate.is_empty() {
            true => plan,
            false => Plan::Gate(Box::new(plan), [contradictions, by_cost(gate)].concat()),
        };
        Ok(plan)
    }

    /// Refuses the statement when, among three relations or more, a semi-join PostgreSQL pulls up counted as one, a condition of `spanning` that can fail reads several of them without the engine joining them by every equality PostgreSQL derives, as `unlinked_failing` says from whether a semi-join hides equalities `semi_join_equalities` cannot see (`hidden`) and the equalities of each relation's own conditions in `restrictions`, beside the columns `implied` settled.
    fn note_unlinked_failing(
        &mut self,
        flat: &Flat,
        spanning: &[Spanning],
        restrictions: (&[Vec<Bound>], &[usize]),
        hidden: bool,
    ) {
        let semi_joins: usize = flat
            .quals
            .iter()
            .flatten()
            .filter(|qual| semi_join(qual))
            .count();
        let relations: usize = flat
            .bases
            .iter()
            .filter(|base| !matches!(base.source, Source::OneRow))
            .count()
            + semi_joins;
        if relations > PAIRWISE_JOIN_RELATIONS && unlinked_failing(spanning, restrictions, hidden) {
            self.declined = true;
        }
    }

    /// The order the engine joins `bases`, of at most `rows` rows each, in, each relation's first column in that order, and the conditions of `linking`, by the relations each reads, applied at each place in it, `last` at the end: `FROM` order, unless it forms a cross product past `MAX_PRODUCT_ROWS` rows at a relation no condition links to those before it, when relations that read none before them are joined as PostgreSQL's planner joins them, through their conditions first, or unless a condition linking relations can fail, when relations no linking condition reads are joined after the others, as PostgreSQL's join search joins such a relation only once no join condition is left, so the condition is computed on its relations' pairs before such a relation can leave no rows; a cross product that order still forms is capped as it runs.
    fn join_order(
        &self,
        bases: &[Base],
        rows: &[usize],
        linking: Vec<(Vec<usize>, Bound)>,
        last: Vec<Bound>,
    ) -> (Vec<usize>, Vec<usize>, Vec<Vec<Bound>>) {
        let links: Vec<&[usize]> = linking
            .iter()
            .map(|(owners, _)| owners.as_slice())
            .collect();
        let mut order: Vec<usize> = (0..bases.len()).collect();
        let reordered: bool = bases.iter().all(|base| reorderable(&base.source));
        if unkeyed_product(rows, &order, &links) && reordered {
            order = linked_order(bases.len(), &links);
        } else if reordered && linking.iter().any(|(_, qual)| fallible(qual)) {
            let (linked, clauseless): (Vec<usize>, Vec<usize>) = order
                .iter()
                .partition(|relation| links.iter().any(|owners| owners.contains(relation)));
            order = [linked, clauseless].concat();
        }
        let mut position: Vec<usize> = vec![0; order.len()];
        let mut moved_starts: Vec<usize> = vec![0; order.len()];
        let mut width: usize = 0;
        for (at, index) in order.iter().enumerate() {
            position[*index] = at;
            moved_starts[*index] = width;
            width += bases[*index].width;
        }
        let mut joins: Vec<Vec<Bound>> = vec![Vec::new(); bases.len()];
        for (owners, qual) in linking {
            let at: usize = owners
                .iter()
                .map(|relation| position[*relation])
                .max()
                .unwrap_or(0);
            joins[at].push(qual);
        }
        if let Some(final_joins) = joins.last_mut() {
            final_joins.extend(last);
        }
        (order, moved_starts, joins)
    }

    /// `quals` `placed` by the `bases` starting at `starts`, each base's restrictions without those `pushed_to_preserved_side` moves below an outer join; the statement is refused when one it cannot move can fail.
    fn placed_below_outer_joins(
        &mut self,
        quals: Vec<Bound>,
        bases: &mut [Base],
        starts: &[usize],
        owner: &dyn Fn(usize) -> Option<usize>,
    ) -> Placed {
        let mut placed: Placed = placed(quals, bases.len(), owner);
        let restrictions: Vec<Vec<Bound>> = std::mem::take(&mut placed.restrictions);
        for ((base, start), restriction) in bases.iter_mut().zip(starts).zip(restrictions) {
            let (kept, refused): (Vec<Bound>, bool) =
                pushed_to_preserved_side(base, *start, restriction);
            self.declined |= refused;
            placed.restrictions.push(kept);
        }
        placed
    }

    /// A base relation's rows as a plan, of which the query reads the columns at `read`.
    fn base_plan(&mut self, base: Base, read: &[usize], alone: bool) -> Result<Plan, Unbound> {
        Ok(match base.source {
            Source::OneRow => Plan::OneRow,
            Source::Table(table) => Plan::Table(table),
            Source::Values(rows) => Plan::Values(rows),
            Source::Subquery(query) => Plan::Subquery(Box::new(query), Vec::new()),
            Source::Materialized(query) => query.plan,
            Source::OuterJoin(join) => self.outer_join_plan(*join, read, alone)?,
            Source::Function(scan) => Plan::FunctionScan(scan),
            Source::Metric(scan) => Plan::MetricScan(scan),
            Source::View(view) => {
                return Err(refused(format!(
                    "semantic view \"{}\" has its rows read only alone in a query's FROM; select SUM of its metrics, or COUNT(*), grouped by its dimensions",
                    view.name
                )));
            }
        })
    }

    /// An outer join's plan: each side planned and projected to the columns the query or the join's conditions read, NULL for the rest, as PostgreSQL computes a pulled-up subquery's expressions beneath the join that may null them; the statement is refused when a side can fail, or when the join has no condition and could form more than `MAX_PRODUCT_ROWS` rows. A condition that can fail is answered only for a left or right join that is `alone` in its query, with no other condition PostgreSQL could reduce it by, of two sides that are each one plain relation (`plain_side`), as PostgreSQL computes it: a condition reading only the nullable side filters that side before the join, as PostgreSQL pushes it into its scan, and the others are tested by cost for each pair whose keys match; a row limit then refuses the statement (`cut_risk`), since PostgreSQL may stop before a failing pair. Otherwise such a condition is refused.
    fn outer_join_plan(
        &mut self,
        join: OuterJoin,
        read: &[usize],
        alone: bool,
    ) -> Result<Plan, Unbound> {
        let OuterJoin {
            side,
            left,
            right,
            on,
            pushed,
            reducing: [left_reducing, right_reducing],
        } = join;
        let (left_pushed, right_pushed): (Vec<Bound>, Vec<Bound>) = match side {
            JoinSide::Right => (left_reducing, [pushed, right_reducing].concat()),
            _ => ([pushed, left_reducing].concat(), right_reducing),
        };
        let mut needed: Vec<usize> = read.to_vec();
        needed.extend(on.iter().flat_map(Bound::columns));
        let answered: bool = on.iter().any(fallible)
            && alone
            && side != JoinSide::Full
            && plain_side(&left)
            && plain_side(&right)
            && on.iter().all(answerable_condition);
        if on.iter().any(fallible) && !answered {
            self.declined = true;
        }
        if on.iter().all(foldable)
            && flat_rows(&left).saturating_mul(flat_rows(&right)) > MAX_PRODUCT_ROWS
        {
            self.declined = true;
        }
        let offset: usize = left.scope.len();
        let left: Plan = self.side_plan(left, |index| needed.contains(&index), left_pushed)?;
        let right: Plan = self.side_plan(
            right,
            |index| needed.contains(&(offset + index)),
            right_pushed,
        )?;
        if !answered {
            return Ok(Plan::OuterJoin(side, Box::new(left), Box::new(right), on));
        }
        self.cut_risk = true;
        let nullable = |column: &usize| (*column >= offset) == (side == JoinSide::Left);
        let (pushed, on): (Vec<Bound>, Vec<Bound>) = on.into_iter().partition(|qual| {
            let columns: Vec<usize> = qual.columns();
            !columns.is_empty() && columns.iter().all(nullable)
        });
        let (left, right): (Plan, Plan) = match side {
            JoinSide::Left => (
                left,
                filtered(
                    right,
                    pushed
                        .iter()
                        .map(|qual| qual.reindexed(&|column| column - offset))
                        .collect(),
                ),
            ),
            _ => (filtered(left, pushed), right),
        };
        Ok(Plan::OuterJoin(
            side,
            Box::new(left),
            Box::new(right),
            by_cost(on),
        ))
    }

    /// One side of an outer join planned and projected to its scope's columns, those `read` does not take NULL, filtered by its own conditions and the query's conditions `pushed` below the join, which join its own conditions when it is more than one plain relation or holds an outer join (`joined_side`), so each filters the relation it reads; the statement is refused when the side computes anything else that can fail, or when a pushed condition that can fail reads a column an outer join it holds can make NULL (`nullable_columns`).
    fn side_plan(
        &mut self,
        flat: Flat,
        read: impl Fn(usize) -> bool,
        pushed: Vec<Bound>,
    ) -> Result<Plan, Unbound> {
        let targets: Vec<Bound> = flat
            .scope
            .iter()
            .enumerate()
            .map(|(index, column)| match read(index) {
                true => column.expr.clone(),
                false => Bound {
                    expr: Expr::Constant(Value::Null),
                    sql_type: column.expr.sql_type,
                },
            })
            .collect();
        if targets.iter().any(fallible) || flat.quals.iter().flatten().any(fallible) {
            self.declined = true;
        }
        let mut flat: Flat = flat;
        let mut pushed: Vec<Bound> = pushed;
        let joined: bool = !pushed.is_empty() && !plain_side(&flat);
        if joined {
            let nullable: Vec<usize> = nullable_columns(&flat);
            let nulled = |qual: &Bound| {
                qual.columns()
                    .iter()
                    .any(|column| nullable.contains(column))
            };
            if flat.bases.iter().any(|base| source_can_fail(&base.source))
                || pushed.iter().any(|qual| fallible(qual) && nulled(qual))
            {
                self.declined = true;
            }
            flat.quals.push(std::mem::take(&mut pushed));
        }
        let input: Plan = self.input_plan(flat, &targets, false)?;
        if !joined && can_fail(&input) {
            self.declined = true;
        }
        Ok(Plan::Project(Box::new(filtered(input, pushed)), targets))
    }
}

/// `restriction`, the conditions reading only `base` of a query's `FROM` list, at column `start`, without those PostgreSQL 17's `distribute_qual_to_rels` pushes below `base` when it is a left or right join: each reading columns only of its preserved side, calling nothing volatile and holding no subquery. Those join the side's scan filters, over its columns, which PostgreSQL computes on each of its rows, matched or not, before the join, ordered by cost. The engine does so when the side is one plain relation (`plain_side`), and when it is an inner join of plain relations or holds an outer join (`joined_side`), whose own conditions they join, as PostgreSQL distributes them to the relations they read there, and on below that outer join by this rule; for any other side, whose plan it cannot follow, it keeps them above the join, where they still see every row of the side, and reports `true`, refusing the statement, when one can fail and the restriction holds another condition, kept or pushed, that could drop rows before it.
fn pushed_to_preserved_side(
    base: &mut Base,
    start: usize,
    restriction: Vec<Bound>,
) -> (Vec<Bound>, bool) {
    let Source::OuterJoin(join) = &mut base.source else {
        return (restriction, false);
    };
    let offset: usize = join.left.scope.len();
    let reduced_refused: bool = reducing_below(join, start, &restriction);
    let (side, from): (&Flat, usize) = match join.side {
        JoinSide::Left => (&join.left, 0),
        JoinSide::Right => (&join.right, offset),
        JoinSide::Full => return (restriction, reduced_refused),
    };
    let width: usize = side.scope.len();
    let preserved = |qual: &Bound| {
        let columns: Vec<usize> = qual.columns();
        !columns.is_empty()
            && !qual.volatile()
            && !has_sublink(qual)
            && columns
                .iter()
                .all(|column| (start + from..start + from + width).contains(column))
    };
    let (pushed, kept): (Vec<Bound>, Vec<Bound>) = restriction.into_iter().partition(preserved);
    if !plain_side(side) && !joined_side(side) {
        let refused: bool = pushed.len() + kept.len() > 1 && pushed.iter().any(fallible);
        return ([kept, pushed].concat(), refused || reduced_refused);
    }
    let scope: Vec<ScopeColumn> = side.scope.clone();
    join.pushed.extend(
        pushed
            .iter()
            .map(|qual| substituted(&qual.reindexed(&|column| column - start - from), &scope)),
    );
    (kept, reduced_refused)
}

/// Adds to `join.reducing` each condition of `restriction`, the conditions reading only the outer join's base at column `start`, that can fail and rejects NULL on a side the join can make NULL (`rejects_nulls`), reading only that side: PostgreSQL 17's `reduce_outer_joins` turns the join inner on that side under it, and `distribute_qual_to_rels` then computes it on each of that side's rows before the join. The condition still filters above the join, where it holds for no row the join makes NULL. Reports `true`, refusing the statement, when such a side is one whose plan the engine cannot follow, neither `plain_side` nor `joined_side`.
fn reducing_below(join: &mut OuterJoin, start: usize, restriction: &[Bound]) -> bool {
    let offset: usize = join.left.scope.len();
    let nullable: [bool; 2] = match join.side {
        JoinSide::Left => [false, true],
        JoinSide::Right => [true, false],
        JoinSide::Full => [true, true],
    };
    let mut refused: bool = false;
    for (index, (side, from)) in [(&join.left, 0), (&join.right, offset)]
        .into_iter()
        .enumerate()
    {
        let columns = start + from..start + from + side.scope.len();
        let reduces = |qual: &&Bound| {
            let read: Vec<usize> = qual.columns();
            nullable[index]
                && fallible(qual)
                && !read.is_empty()
                && read.iter().all(|column| columns.contains(column))
                && !qual.volatile()
                && !has_sublink(qual)
                && rejects_nulls(qual, true)
        };
        let reducing: Vec<&Bound> = restriction.iter().filter(reduces).collect();
        if reducing.is_empty() {
            continue;
        }
        if !plain_side(side) && !joined_side(side) {
            refused = true;
            continue;
        }
        let scope: Vec<ScopeColumn> = side.scope.clone();
        let moved: Vec<Bound> = reducing
            .into_iter()
            .map(|qual| substituted(&qual.reindexed(&|column| column - start - from), &scope))
            .collect();
        join.reducing[index].extend(moved);
    }
    refused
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

/// `plan`'s rows that every condition of `quals` holds for, tested by cost.
fn filtered(plan: Plan, quals: Vec<Bound>) -> Plan {
    match quals.is_empty() {
        true => plan,
        false => Plan::Filter(Box::new(plan), by_cost(quals)),
    }
}

/// Whether `flat`, an outer join's side, is an inner join of plain relations, each as `plain_side` reads one, or holds an outer join, with no grouping, whose conditions the engine places, apart from those an outer join it holds keeps for folding (`folded`), on the relations they read as it places a `FROM` list's, pushing them on below an outer join it holds by the same rule.
fn joined_side(flat: &Flat) -> bool {
    let outer = |base: &Base| matches!(base.source, Source::OuterJoin(_));
    flat.grouping.is_none()
        && (flat.bases.len() > 1 || flat.bases.iter().any(outer))
        && flat.bases.iter().all(|base| match &base.source {
            Source::Values(rows) => rows.len() > 1,
            source => matches!(
                source,
                Source::Table(_) | Source::Materialized(_) | Source::OuterJoin(_)
            ),
        })
}

/// The columns of `flat`'s relations that an outer join among them can make NULL: the nullable side of a left or right join and both sides of a full join. PostgreSQL's `reduce_outer_joins` turns such a join into an inner join under a condition that rejects NULL there, as one that can fail does, and then computes it on every row of the relation it reads, which the engine, testing it above the join, does not.
fn nullable_columns(flat: &Flat) -> Vec<usize> {
    let mut start: usize = 0;
    let mut columns: Vec<usize> = Vec::new();
    for base in &flat.bases {
        if let Source::OuterJoin(join) = &base.source {
            let offset: usize = start + join.left.scope.len();
            let nulled: std::ops::Range<usize> = match join.side {
                JoinSide::Left => offset..start + base.width,
                JoinSide::Right => start..offset,
                JoinSide::Full => start..start + base.width,
            };
            columns.extend(nulled);
        }
        start += base.width;
    }
    columns
}

/// Whether scanning `source`, a relation of an outer join's side `joined_side` accepts, computes something that can fail: a `VALUES` row's expression or a common table expression's plan.
fn source_can_fail(source: &Source) -> bool {
    match source {
        Source::Values(rows) => rows.iter().flatten().any(fallible),
        Source::Materialized(query) => can_fail(&query.plan),
        _ => false,
    }
}

/// Whether an outer join side `flat` is one table, `VALUES` list of several rows or common table expression with no condition of its own, which PostgreSQL scans with the conditions it pushes into it and nothing else; it reads the columns of a single-row `VALUES` as constants and folds the conditions over them as it plans.
fn plain_side(flat: &Flat) -> bool {
    flat.quals.iter().all(Vec::is_empty)
        && matches!(flat.bases.as_slice(), [base] if match &base.source {
            Source::Values(rows) => rows.len() > 1,
            source => matches!(source, Source::Table(_) | Source::Materialized(_)),
        })
}

/// Whether the engine tests an outer join's condition `qual` as PostgreSQL does: it calls nothing volatile and reads no subquery or outer query, and when it can fail it reads a column and is no equality a hash join may key on, whose sides PostgreSQL computes for every row of each side.
fn answerable_condition(qual: &Bound) -> bool {
    !qual.volatile()
        && !qual
            .descendants()
            .iter()
            .any(|each| matches!(each.expr, Expr::Sublink(_) | Expr::Outer(_)))
        && !(fallible(qual)
            && (qual.columns().is_empty() || matches!(qual.expr, Expr::Call(Op::Equal, _))))
}

/// The most rows a base relation's source can answer.
fn base_rows(source: &Source) -> usize {
    match source {
        Source::OneRow => 1,
        Source::Table(table) => table.rows.len(),
        Source::Values(rows) => rows.len(),
        Source::Subquery(query) | Source::Materialized(query) => query.plan.row_bound(),
        Source::OuterJoin(join) => flat_rows(&join.left).saturating_mul(flat_rows(&join.right)),
        Source::Function(scan) => scan.rows,
        Source::View(_) | Source::Metric(_) => usize::MAX,
    }
}

/// The most rows `base`, whose columns start at `start`, keeps under its own conditions in `restriction`: for a table, a condition pinning one of its columns to one value (`Bound::pinned_column`), such as `c.oid = a.attcollation` in a subquery correlated to `a`, keeps at most `Table::most_sharing_one_value` rows; otherwise `base_rows`.
fn restricted_rows(base: &Base, start: usize, restriction: &[Bound]) -> usize {
    let rows: usize = base_rows(&base.source);
    let Source::Table(table) = &base.source else {
        return rows;
    };
    restriction
        .iter()
        .filter_map(Bound::pinned_column)
        .filter_map(|index| index.checked_sub(start))
        .map(|column| table.most_sharing_one_value(column))
        .fold(rows, usize::min)
}

/// Whether joining relations of `rows` rows each in `order`, each condition of `links`, by the relations it reads, applied once they are all joined, forms a cross product past `MAX_PRODUCT_ROWS` rows at a relation no condition links to those before it, as `ta` and `ia` before `i` in Tableau's `pg_attribute ta, pg_attribute ia, ..., pg_index i` in their `FROM` order.
fn unkeyed_product(rows: &[usize], order: &[usize], links: &[&[usize]]) -> bool {
    let mut joined: usize = 1;
    order.iter().enumerate().any(|(at, relation)| {
        let product: usize = joined.saturating_mul(rows[*relation]);
        let keyed: bool = joins_next(links, *relation, &order[..at]);
        let unkeyed: bool = at > 0 && !keyed && rows[*relation] > 1 && product > MAX_PRODUCT_ROWS;
        joined = product;
        unkeyed
    })
}

/// The order PostgreSQL's planner joins `count` relations in when `links` lists the relations each join condition reads: from the first, each next relation the first in `FROM` order that a condition links to those already joined, or the first left when none is.
fn linked_order(count: usize, links: &[&[usize]]) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::with_capacity(count);
    let mut left: Vec<usize> = (0..count).collect();
    while !left.is_empty() {
        let at: usize = left
            .iter()
            .position(|relation| joins_next(links, *relation, &order))
            .unwrap_or(0);
        order.push(left.remove(at));
    }
    order
}

/// Whether a condition of `links`, each listing the two or more relations it reads, reads `relation` and otherwise only relations `joined` holds, so the engine applies it once `relation` joins them.
fn joins_next(links: &[&[usize]], relation: usize, joined: &[usize]) -> bool {
    links
        .iter()
        .any(|owners| owners.contains(&relation) && reads_only(owners, relation, joined))
}

/// Whether every relation of `owners` is `relation` or one `joined` holds.
fn reads_only(owners: &[usize], relation: usize, joined: &[usize]) -> bool {
    owners
        .iter()
        .all(|owner| *owner == relation || joined.contains(owner))
}

/// The type of each of the first `width` columns that `bounds` read, `None` for one they do not.
fn column_types<'a>(bounds: impl Iterator<Item = &'a Bound>, width: usize) -> Vec<Option<SqlType>> {
    let mut types: Vec<Option<SqlType>> = vec![None; width];
    for each in bounds.flat_map(Bound::descendants) {
        if let (Expr::Column(index), sql_type) = (&each.expr, each.sql_type)
            && let Some(slot) = types.get_mut(*index)
        {
            *slot = Some(sql_type);
        }
    }
    types
}

/// The columns of relations joined in another order than `FROM`'s, back in `FROM` order: each column of `types` read where `moved` put it, NULL for one nothing reads.
fn restored(types: &[Option<SqlType>], moved: &dyn Fn(usize) -> usize) -> Vec<Bound> {
    types
        .iter()
        .enumerate()
        .map(|(index, sql_type)| match sql_type {
            Some(sql_type) => column(moved(index), *sql_type),
            None => Bound {
                expr: Expr::Constant(Value::Null),
                sql_type: plain(PgType::Text),
            },
        })
        .collect()
}

/// The conditions of a `FROM` list placed by the relations they read.
struct Placed {
    /// Those reading no relation and calling nothing volatile, tested once before any row.
    gate: Vec<Bound>,
    /// Those reading one relation, by that relation.
    restrictions: Vec<Vec<Bound>>,
    /// Those reading no relation but calling something volatile, or a semi-join or anti-join `pull_up_sublinks` made over a relation the planner then read as constants, such as a single-row `VALUES`, which stays a join PostgreSQL computes after the scans of the query's relations: applied once every relation is joined.
    last: Vec<Bound>,
    /// Those reading several relations, each with the relations it reads.
    linking: Vec<(Vec<usize>, Bound)>,
    /// Each condition of `linking` as `unlinked_failing` reads it.
    spanning: Vec<Spanning>,
}

/// `quals` placed by the relations of `count` that `owner` says their columns belong to.
fn placed(quals: Vec<Bound>, count: usize, owner: &dyn Fn(usize) -> Option<usize>) -> Placed {
    let mut placed: Placed = Placed {
        gate: Vec::new(),
        restrictions: vec![Vec::new(); count],
        last: Vec::new(),
        linking: Vec::new(),
        spanning: Vec::new(),
    };
    for qual in quals {
        let mut owners: Vec<usize> = qual.columns().into_iter().filter_map(owner).collect();
        owners.sort_unstable();
        owners.dedup();
        if owners.len() > 1 {
            placed
                .spanning
                .push((owners.clone(), fallible(&qual), column_key(&qual, owner)));
        }
        match (owners.as_slice(), qual.volatile() || semi_join(&qual)) {
            ([], false) => placed.gate.push(qual),
            ([], true) => placed.last.push(qual),
            ([only], _) => placed.restrictions[*only].push(qual),
            (many, _) => {
                placed.linking.push((many.to_vec(), qual));
            }
        }
    }
    placed
}

/// Whether `side` is a constant PostgreSQL's planner folds before it forms equivalence classes: a non-NULL constant, or a cast of one it computes whole (`foldable`), as `11` read as an `oid` in `n.oid = 11`.
fn class_constant(side: &Bound) -> bool {
    match &side.expr {
        Expr::Constant(value) => *value != Value::Null,
        Expr::Cast(input) => foldable(side) && class_constant(input),
        _ => false,
    }
}

/// The two sides of `qual` when it is an equality PostgreSQL merges into an equivalence class the engine derives from as PostgreSQL does (`implied`): two plain columns, or a plain column and a constant it folds (`class_constant`), of one operator family (`one_family`).
fn derivable(qual: &Bound) -> Option<[&Bound; 2]> {
    let sides: [&Bound; 2] = equivalence(qual)?;
    let plain = |side: &Bound| matches!(side.expr, Expr::Column(_)) || class_constant(side);
    (sides.iter().all(|side| plain(side))
        && sides
            .iter()
            .any(|side| matches!(side.expr, Expr::Column(_)))
        && one_family(sides[0].sql_type, sides[1].sql_type))
    .then_some(sides)
}

/// Whether PostgreSQL 17 merges an equality of `left` and `right` into one equivalence class: the same type, or two of `smallint`, `integer` and `bigint`, whose `=` operators share the `integer_ops` operator family, so it derives an equality between any two of its members.
fn one_family(left: SqlType, right: SqlType) -> bool {
    let integer = |sql_type: SqlType| {
        sql_type.domain.is_none()
            && matches!(sql_type.pg_type, PgType::Int2 | PgType::Int4 | PgType::Int8)
    };
    left == right || (integer(left) && integer(right))
}

/// What `implied` derives from a join's conditions.
struct Implied {
    /// The equalities PostgreSQL derives that no condition states.
    derived: Vec<Bound>,
    /// The columns of each class `implied` derives every equality of: one holding at most one constant, none of whose columns another equality reads, such as one of an expression or of types in different operator families, which PostgreSQL's class may span.
    settled: Vec<usize>,
}

/// The equalities PostgreSQL 17 derives from the equivalence classes `quals`' equalities form (`generate_base_implied_equalities`), beside those already written: in a class holding a constant, each column equal to it, which filters its relation before any join, and each other constant equal to it, which reads no relation and so skips every row before any is read when two differ, as PostgreSQL's one-time filter does; and in each class, two columns of one relation equal, and one column of each two relations no written equality links. Each holds wherever `quals` all hold, so they change no answer; they only keep the rows PostgreSQL never reaches from a condition that can fail.
fn implied(quals: &[Bound], owner: &dyn Fn(usize) -> Option<usize>) -> Implied {
    let tangled: Vec<usize> = quals
        .iter()
        .filter(|qual| equivalence(qual).is_some() && derivable(qual).is_none())
        .flat_map(Bound::columns)
        .collect();
    let mut implied: Implied = Implied {
        derived: Vec::new(),
        settled: Vec::new(),
    };
    let equalities: Vec<(&Bound, [&Bound; 2])> = quals
        .iter()
        .filter_map(|qual| Some((qual, derivable(qual)?)))
        .collect();
    let mut classes: Vec<Vec<&Bound>> = Vec::new();
    for (_, pair) in &equalities {
        let (joined, apart): (Vec<Vec<&Bound>>, Vec<Vec<&Bound>>) = classes
            .into_iter()
            .partition(|class| class.contains(&pair[0]) || class.contains(&pair[1]));
        let mut merged: Vec<&Bound> = joined.concat();
        for side in pair {
            if !merged.contains(side) {
                merged.push(side);
            }
        }
        classes = apart;
        classes.push(merged);
    }
    let written = |left: &Bound, right: &Bound| {
        equalities
            .iter()
            .any(|(_, pair)| *pair == [left, right] || *pair == [right, left])
    };
    let Some((truth, _)) = equalities.first() else {
        return implied;
    };
    let equal = |left: &Bound, right: &Bound| Bound {
        expr: Expr::Call(Op::Equal, vec![left.clone(), right.clone()]),
        sql_type: truth.sql_type,
    };
    let derived: &mut Vec<Bound> = &mut implied.derived;
    for class in classes {
        let (constants, columns): (Vec<&Bound>, Vec<&Bound>) =
            class.into_iter().partition(|side| class_constant(side));
        let indices: Vec<usize> = columns.iter().flat_map(|column| column.columns()).collect();
        if constants.len() <= 1 && !indices.iter().any(|index| tangled.contains(index)) {
            implied.settled.extend(indices);
        }
        match constants.as_slice() {
            [] => {}
            [constant, others @ ..] => {
                derived.extend(
                    columns
                        .iter()
                        .filter(|column| !written(column, constant))
                        .map(|column| equal(column, constant)),
                );
                derived.extend(others.iter().map(|other| equal(other, constant)));
            }
        }
        let relation = |side: &Bound| match side.expr {
            Expr::Column(index) => owner(index),
            _ => None,
        };
        let links: Vec<(Option<usize>, Option<usize>)> = equalities
            .iter()
            .filter(|(_, [left, right])| columns.contains(left) && columns.contains(right))
            .map(|(_, [left, right])| (relation(left), relation(right)))
            .collect();
        for (at, column) in columns.iter().enumerate() {
            let earlier: Vec<&Bound> = columns[..at].to_vec();
            if let Some(same) = earlier
                .iter()
                .find(|other| relation(other) == relation(column))
            {
                if !written(same, column) {
                    derived.push(equal(same, column));
                }
                continue;
            }
            for other in earlier {
                let pair = (relation(column), relation(other));
                let linked: bool = links.contains(&pair) || links.contains(&(pair.1, pair.0));
                if !linked && earlier_first(&columns, other, &relation) {
                    derived.push(equal(other, column));
                }
            }
        }
    }
    implied
}

/// Whether `column` is the first column of its relation in `columns`, so `implied` links each relation once.
fn earlier_first(
    columns: &[&Bound],
    column: &Bound,
    relation: &dyn Fn(&Bound) -> Option<usize>,
) -> bool {
    columns
        .iter()
        .find(|each| relation(each) == relation(column))
        .is_some_and(|first| *first == column)
}

/// Whether `qual`, a condition of a query's `AND` list, is one PostgreSQL's planner folds to false or NULL before it reads a row, so it plans no scan and the query returns no rows: it reads no column or parameter, calls only immutable functions, and computes false or NULL without error.
pub(crate) fn folds_false(qual: &Bound, session: &Session) -> bool {
    let inputs: Inputs = Inputs {
        parameters: &[],
        row: &[],
        sublinks: None,
    };
    foldable(qual)
        && !qual
            .descendants()
            .iter()
            .any(|each| matches!(each.expr, Expr::Parameter(_)))
        && matches!(
            evaluate(qual, &inputs, session),
            Ok(Value::Bool(false) | Value::Null)
        )
}

/// One row of `view`'s columns, each NULL of its type: the rows a semantic view reads under a condition that folds to false, which leaves none of them.
fn null_row(view: &SemanticView) -> Vec<Bound> {
    view.columns
        .iter()
        .map(|(_, sql_type)| Bound {
            expr: Expr::Constant(Value::Null),
            sql_type: *sql_type,
        })
        .collect()
}

/// Whether every column `qual` reads is in `settled`.
fn settles(qual: &Bound, settled: &[usize]) -> bool {
    qual.columns().iter().all(|column| settled.contains(column))
}

/// Each plain column, with its relation, that an equality of one relation's own conditions in `restrictions` reads, such as `b.k` of `b.k = 1` or both of `b.k = b.m`, unless `implied` derives every equality of its class, so its columns are `settled`.
fn pinned(restrictions: &[Vec<Bound>], settled: &[usize]) -> Vec<(usize, usize)> {
    let mut pinned: Vec<(usize, usize)> = Vec::new();
    for (relation, quals) in restrictions.iter().enumerate() {
        let underived = quals
            .iter()
            .filter(|qual| derivable(qual).is_none() || !settles(qual, settled));
        for side in underived.filter_map(equivalence).flatten() {
            if let Expr::Column(index) = side.expr {
                pinned.push((index, relation));
            }
        }
    }
    pinned
}

/// Whether the engine may join a relation of `source` in another place than its `FROM` order: one that reads no relation before it, as a table, `VALUES`, a derived table, a common table expression and a set-returning function of constants that cannot fail do, but an outer join or a function reading a column may.
fn reorderable(source: &Source) -> bool {
    match source {
        Source::Function(scan) => !scan.fails && scan.call.columns().is_empty(),
        _ => matches!(
            source,
            Source::OneRow
                | Source::Table(_)
                | Source::Values(_)
                | Source::Subquery(_)
                | Source::Materialized(_)
        ),
    }
}

/// The most rows the relations of `flat` can join to.
fn flat_rows(flat: &Flat) -> usize {
    flat.bases
        .iter()
        .map(|base| base_rows(&base.source))
        .fold(1, usize::saturating_mul)
}

/// `query`, bound apart, as a base relation of its own rows under `relation`, its columns renamed by `aliases`.
fn based(
    source: fn(BoundQuery) -> Source,
    query: BoundQuery,
    relation: Option<String>,
    aliases: &[String],
) -> Result<Flat, Unbound> {
    let label: &str = relation.as_deref().unwrap_or("unnamed_subquery");
    let names: Vec<String> = renamed_names(query.names.clone(), aliases, label)?;
    let types: Vec<SqlType> = query.types.clone();
    let scope: Vec<ScopeColumn> = names
        .into_iter()
        .zip(&types)
        .enumerate()
        .map(|(index, (name, sql_type))| ScopeColumn {
            schema: None,
            relation: relation.clone(),
            name,
            expr: column(index, *sql_type),
            readable: true,
            qualified_only: false,
            merged: false,
            row_type: None,
        })
        .collect();
    Ok(Flat {
        bases: vec![Base {
            width: types.len(),
            source: source(query),
        }],
        scope,
        quals: Vec::new(),
        values: Vec::new(),
        folded: Vec::new(),
        grouping: None,
    })
}

/// Whether `qual` has a correlated subquery.
fn reads_outer_subquery(qual: &Bound) -> bool {
    qual.descendants()
        .iter()
        .any(|each| matches!(&each.expr, Expr::Sublink(sublink) if !sublink.args.is_empty()))
}
