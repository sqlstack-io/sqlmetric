//! Binding explicit joins as PostgreSQL's parse analysis binds them: inner and cross joins flattened into the query's relations, their conditions joining its condition lists, and outer joins kept whole as one relation; `USING` and `NATURAL` merging the columns they name.

use sqlbabel_syntax::expressions::queries::models::{Join, JoinKind};

use crate::bind::_helpers::relations::flatten::joined;
use crate::bind::_helpers::relations::queries::{column, conjuncts};
use crate::bind::_helpers::relations::set_projection::refuse_set_returning;
use crate::bind::_helpers::scalars::coercion::{common_type, resolve};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    Base, Binder, Bound, Expr, Flat, JoinSide, Op, OuterJoin, ScopeColumn, Source, Unbound,
};
use crate::constants::{
    AMBIGUOUS_COLUMN, DUPLICATE_COLUMN, FEATURE_NOT_SUPPORTED, UNDEFINED_COLUMN, UNDEFINED_FUNCTION,
};
use crate::errors::EngineError;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{PgType, SqlType, Value};

/// Refused with 42883, as PostgreSQL's lookup of a `USING` pair's `=` refuses it, when no `=` operator takes `types`, two typed columns. The engine resolves `=` between any two of the types it computes with exactly when PostgreSQL 17 does, so a failed resolution is PostgreSQL's; an untyped side is refused, and a catalog type, which the engine does not compute with, is refused.
fn refuse_missing_equality(types: [SqlType; 2]) -> Result<(), Unbound> {
    let [left, right] = types.map(|each| each.pg_type);
    if [left, right]
        .iter()
        .any(|each| matches!(each, PgType::Catalog(_)))
    {
        return Err(Unbound::Unsupported);
    }
    if left == PgType::Unknown || right == PgType::Unknown {
        return Ok(());
    }
    match resolve("=", &[left, right], true) {
        Err(Unbound::Unsupported) => Err(Unbound::Refused(EngineError::new(
            UNDEFINED_FUNCTION,
            format!(
                "operator does not exist: {} = {}",
                type_facts(left).name,
                type_facts(right).name
            ),
        ))),
        _ => Ok(()),
    }
}

/// A column `USING` names: its index in the left scope and in the right, and the type both are read as.
type Merge = (usize, usize, SqlType);

/// The columns a `USING` or `NATURAL` join merges: their names, and where each side has them.
struct Using {
    names: Vec<String>,
    merges: Vec<Merge>,
}

/// The index of the one column of `scope` an unqualified `name` reads; refused with 42703 when none does and 42702 when several do, naming `side`.
fn using_column(scope: &[ScopeColumn], name: &str, side: &str) -> Result<usize, Unbound> {
    let mut found = scope
        .iter()
        .enumerate()
        .filter(|(_, column)| !column.qualified_only && column.name == name);
    match (found.next(), found.next()) {
        (Some((index, column)), None) if column.readable => Ok(index),
        (Some(_), None) => Err(Unbound::Unsupported),
        (Some(_), Some(_)) => Err(Unbound::Refused(EngineError::new(
            AMBIGUOUS_COLUMN,
            format!("common column name \"{name}\" appears more than once in {side} table"),
        ))),
        (None, _) => Err(Unbound::Refused(EngineError::new(
            UNDEFINED_COLUMN,
            format!("column \"{name}\" specified in USING clause does not exist in {side} table"),
        ))),
    }
}

/// The names a `NATURAL` join merges: each unqualified column name of `left` that `right` also has, in `left`'s order.
fn natural_names(left: &[ScopeColumn], right: &[ScopeColumn]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for column in left.iter().filter(|column| !column.qualified_only) {
        let shared = right
            .iter()
            .any(|other| !other.qualified_only && other.name == column.name);
        if shared && !names.contains(&column.name) {
            names.push(column.name.clone());
        }
    }
    names
}

/// Whether `qual`, over a row of `left_width` left columns then the right's, is an `=` of an expression of one side with one of the other, which PostgreSQL can hash or merge a full join on.
fn joins_sides(qual: &Bound, left_width: usize) -> bool {
    let Expr::Call(Op::Equal, args) = &qual.expr else {
        return false;
    };
    let side = |bound: &Bound| -> Option<bool> {
        let columns: Vec<usize> = bound.columns();
        match columns.first() {
            None => None,
            Some(first) => {
                let left: bool = *first < left_width;
                columns
                    .iter()
                    .all(|each| (*each < left_width) == left)
                    .then_some(left)
            }
        }
    };
    match args.as_slice() {
        [one, other] => matches!((side(one), side(other)), (Some(a), Some(b)) if a != b),
        _ => false,
    }
}

impl Binder<'_> {
    /// `left` joined by each of `joins` in turn.
    pub(crate) fn bind_joins(&mut self, mut left: Flat, joins: &[Join]) -> Result<Flat, Unbound> {
        for join in joins {
            left = self.bind_join(left, join)?;
        }
        Ok(left)
    }

    /// `left` joined with `join`'s relation: an inner or cross join flattened into one, an outer join a relation of its own. Each pair of `USING` columns is refused as PostgreSQL refuses it: first when no `=` operator takes their types, then when they have no common type.
    fn bind_join(&mut self, left: Flat, join: &Join) -> Result<Flat, Unbound> {
        if join.deferred_condition
            || join.join_hint.is_some()
            || join.match_condition.is_some()
            || !join.pivots.is_empty()
        {
            return Err(Unbound::Unsupported);
        }
        let (side, natural): (Option<JoinSide>, bool) = match join.kind {
            JoinKind::Inner => (None, false),
            JoinKind::Cross if join.on.is_none() && join.using.is_empty() => (None, false),
            JoinKind::Natural => (None, true),
            JoinKind::Left => (Some(JoinSide::Left), false),
            JoinKind::Right => (Some(JoinSide::Right), false),
            JoinKind::Full => (Some(JoinSide::Full), false),
            JoinKind::NaturalLeft => (Some(JoinSide::Left), true),
            JoinKind::NaturalRight => (Some(JoinSide::Right), true),
            JoinKind::NaturalFull => (Some(JoinSide::Full), true),
            _ => return Err(Unbound::Unsupported),
        };
        let right: Flat = self.bind_from_item(&join.this)?;
        let named = |column: &ScopeColumn| column.relation.clone();
        let seen: Vec<Option<String>> = left.scope.iter().map(named).collect();
        if right
            .scope
            .iter()
            .map(named)
            .any(|relation| relation.is_some() && seen.contains(&relation))
        {
            return Err(Unbound::Unsupported);
        }
        let names: Vec<String> = match natural {
            true => natural_names(&left.scope, &right.scope),
            false => join.using.iter().map(identifier_name).collect(),
        };
        let mut merges: Vec<Merge> = Vec::with_capacity(names.len());
        for (position, name) in names.iter().enumerate() {
            if names[..position].contains(name) {
                return Err(Unbound::Refused(EngineError::new(
                    DUPLICATE_COLUMN,
                    format!("column name \"{name}\" appears more than once in USING clause"),
                )));
            }
            let in_left: usize = using_column(&left.scope, name, "left")?;
            let in_right: usize = using_column(&right.scope, name, "right")?;
            let types: [SqlType; 2] = [
                left.scope[in_left].expr.sql_type,
                right.scope[in_right].expr.sql_type,
            ];
            refuse_missing_equality(types)?;
            let common: SqlType = common_type(&types, "JOIN/USING")?;
            merges.push((in_left, in_right, common));
        }
        let using: Using = Using { names, merges };
        match side {
            None => self.inner_join([left, right], join, &using),
            Some(side) => self.outer_join(side, [left, right], join, &using),
        }
    }

    /// `left` and `right` flattened into one `FROM`, the `USING` equalities and `ON` conditions an `AND` list of their own, the merged columns first in scope.
    fn inner_join(
        &mut self,
        [left, right]: [Flat; 2],
        join: &Join,
        using: &Using,
    ) -> Result<Flat, Unbound> {
        let left_columns: usize = left.scope.len();
        let mut flat: Flat = joined(left, right);
        let pairs: Vec<(Bound, Bound)> = using
            .merges
            .iter()
            .map(|(in_left, in_right, sql_type)| {
                Ok((
                    self.cast_to(flat.scope[*in_left].expr.clone(), *sql_type)?,
                    self.cast_to(flat.scope[left_columns + in_right].expr.clone(), *sql_type)?,
                ))
            })
            .collect::<Result<_, Unbound>>()?;
        let mut quals: Vec<Bound> = Vec::new();
        for (one, other) in &pairs {
            quals.push(self.call("=", vec![one.clone(), other.clone()], true)?);
        }
        quals.extend(self.join_condition(join, &flat.scope)?);
        if !quals.is_empty() {
            flat.quals.push(quals);
        }
        let merged: Vec<Bound> = pairs.into_iter().map(|(one, _)| one).collect();
        flat.scope = merged_scope(flat.scope, left_columns, using, merged);
        Ok(flat)
    }

    /// `left` and `right` outer joined as one relation of their columns, the merged columns first in scope; a full join whose conditions PostgreSQL cannot hash or merge is refused with 0A000.
    fn outer_join(
        &mut self,
        side: JoinSide,
        [left, right]: [Flat; 2],
        join: &Join,
        using: &Using,
    ) -> Result<Flat, Unbound> {
        let left_columns: usize = left.scope.len();
        let based = |columns: &[ScopeColumn], offset: usize| -> Vec<ScopeColumn> {
            columns
                .iter()
                .enumerate()
                .map(|(index, each)| ScopeColumn {
                    expr: column(offset + index, each.expr.sql_type),
                    ..each.clone()
                })
                .collect()
        };
        let scope: Vec<ScopeColumn> =
            [based(&left.scope, 0), based(&right.scope, left_columns)].concat();
        let mut on: Vec<Bound> = Vec::new();
        let mut merged: Vec<Bound> = Vec::with_capacity(using.merges.len());
        for (in_left, in_right, sql_type) in &using.merges {
            let one: Bound = self.cast_to(scope[*in_left].expr.clone(), *sql_type)?;
            let other: Bound =
                self.cast_to(scope[left_columns + in_right].expr.clone(), *sql_type)?;
            on.push(self.call("=", vec![one.clone(), other.clone()], true)?);
            merged.push(match side {
                JoinSide::Left => one,
                JoinSide::Right => other,
                JoinSide::Full => Bound {
                    expr: Expr::Coalesce(vec![one, other]),
                    sql_type: *sql_type,
                },
            });
        }
        on.extend(self.join_condition(join, &scope)?);
        let conditions: Vec<&Bound> = on.iter().filter(|qual| !foldable(qual)).collect();
        if side == JoinSide::Full
            && !conditions.is_empty()
            && !conditions
                .iter()
                .any(|qual| joins_sides(qual, left_columns))
        {
            return Err(Unbound::Refused(EngineError::new(
                FEATURE_NOT_SUPPORTED,
                "FULL JOIN is only supported with merge-joinable or hash-joinable join conditions",
            )));
        }
        let width: usize = scope.len();
        let folded: Vec<Vec<Bound>> = [
            left.folded.clone(),
            left.quals.clone(),
            right.folded.clone(),
            right.quals.clone(),
            vec![on.clone()],
        ]
        .concat();
        let values: Vec<Vec<Bound>> = [left.values.clone(), right.values.clone()].concat();
        Ok(Flat {
            bases: vec![Base {
                source: Source::OuterJoin(Box::new(OuterJoin {
                    side,
                    left,
                    right,
                    on,
                    pushed: Vec::new(),
                    reducing: [Vec::new(), Vec::new()],
                })),
                width,
            }],
            scope: merged_scope(scope, left_columns, using, merged),
            quals: Vec::new(),
            values,
            folded,
            grouping: None,
        })
    }

    /// `join`'s `ON` condition as an `AND` list, bound over `scope`: none for a join without one.
    fn join_condition(
        &mut self,
        join: &Join,
        scope: &[ScopeColumn],
    ) -> Result<Vec<Bound>, Unbound> {
        let Some(condition) = &join.on else {
            return Ok(Vec::new());
        };
        let outer: Vec<ScopeColumn> = std::mem::replace(&mut self.scope, scope.to_vec());
        let bound: Result<Bound, Unbound> = self.bind_expression(condition);
        self.scope = outer;
        let bound: Bound = bound?;
        refuse_set_returning(&bound, "JOIN conditions")?;
        let bound: Bound = match bound.sql_type.pg_type {
            PgType::Bool | PgType::Unknown => self.cast_to(bound, plain(PgType::Bool))?,
            _ => return Err(Unbound::Unsupported),
        };
        Ok(match bound.expr {
            Expr::Constant(Value::Bool(true)) => Vec::new(),
            _ => conjuncts(bound, &self.session),
        })
    }
}

/// `scope`, a join's columns, with the columns `using` merges first, reading `merged`, and the columns they merge readable only qualified.
fn merged_scope(
    mut scope: Vec<ScopeColumn>,
    left_columns: usize,
    using: &Using,
    merged: Vec<Bound>,
) -> Vec<ScopeColumn> {
    for (in_left, in_right, _) in &using.merges {
        scope[*in_left].qualified_only = true;
        scope[left_columns + in_right].qualified_only = true;
    }
    let mut columns: Vec<ScopeColumn> = using
        .names
        .iter()
        .zip(merged)
        .map(|(name, expr)| ScopeColumn {
            schema: None,
            relation: None,
            name: name.clone(),
            expr,
            readable: true,
            qualified_only: false,
            merged: true,
            row_type: None,
        })
        .collect();
    columns.extend(scope);
    columns
}
