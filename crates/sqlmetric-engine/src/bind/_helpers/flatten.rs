//! A `FROM` clause flattened as PostgreSQL 17's planner flattens it: simple subqueries, one-row `VALUES` and common table expressions read once pulled up into the query, so only what PostgreSQL evaluates is evaluated; then the plan reading it, each condition applied where PostgreSQL applies it, in the order its costs give.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::TableRef;
use sqlbabel_syntax::expressions::queries::models::{Select, Values};

use crate::bind::_helpers::column_names::identifier_name;
use crate::bind::_helpers::costs::qual_cost;
use crate::bind::_helpers::expressions::plain;
use crate::bind::_helpers::queries::{column, plain_select, plain_table, renamed_names};
use crate::bind::models::{
    Base, Binder, Bound, BoundQuery, Expr, Flat, Op, Plan, ScopeColumn, SetOperation, Source,
    Unbound,
};
use crate::constants::MAX_PRODUCT_ROWS;
use crate::values::models::{PgType, SqlType, Value};

/// Whether PostgreSQL pulls `select` up into the query reading it, as `is_simple_subquery` decides from its clauses: no `DISTINCT`, `ORDER BY`, row limit or `WITH`. Its output columns must also call no volatile function, which the caller checks once they are bound.
fn simple_select(select: &Select) -> bool {
    plain_select(select)
        && !select.distinct
        && select.distinct_on.is_none()
        && select.order_by.is_none()
        && select.limit.is_none()
        && select.offset.is_none()
        && select.fetch.is_none()
        && select.with.is_none()
}

/// `piece`, a `FROM` item, joined after `flat`: its columns and conditions moved past `flat`'s columns.
fn joined(mut flat: Flat, piece: Flat) -> Flat {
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
    flat
}

/// A base relation's rows as a plan.
fn base_plan(base: Base) -> Plan {
    match base.source {
        Source::OneRow => Plan::OneRow,
        Source::Table(table) => Plan::Table(table),
        Source::Values(rows) => Plan::Values(rows),
        Source::Subquery(query) => Plan::Subquery(Box::new(query), Vec::new()),
        Source::Materialized(query) => query.plan,
    }
}

/// The two sides of `qual` when PostgreSQL takes it into an equivalence class: an `=` of two different expressions that call no volatile function. Its planner re-adds such a condition after a relation's other conditions, and derives new ones when two share a side.
fn equivalence(qual: &Bound) -> Option<[&Bound; 2]> {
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
fn by_cost(mut quals: Vec<Bound>) -> Vec<Bound> {
    quals.sort_by_key(qual_cost);
    quals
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
        Plan::Subquery(query, excluded_by) => {
            let unused: Vec<usize> = (0..query.types.len())
                .filter(|local| !read.contains(&(offset + local)))
                .collect();
            Plan::Subquery(Box::new(pruned(*query, &unused)), excluded_by)
        }
        other => other,
    }
}

impl Binder<'_> {
    /// The relations of a `FROM` clause joined by commas, flattened; a join PostgreSQL could make larger than the engine holds falls back, as does an alias two relations share.
    pub(crate) fn bind_from(&mut self, items: &[Expression]) -> Result<Flat, Unbound> {
        let mut flat: Flat = Flat::default();
        for item in items {
            let piece: Flat = self.bind_from_item(item)?;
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
        let rows: usize = flat
            .bases
            .iter()
            .map(|base| base_rows(&base.source))
            .fold(1, usize::saturating_mul);
        if flat.bases.len() > 1 && rows > MAX_PRODUCT_ROWS {
            return Err(Unbound::Unsupported);
        }
        Ok(flat)
    }

    /// One relation of a `FROM` clause, flattened: a derived table or `VALUES` under its alias, a common table expression in reach, or a table `relations` holds; anything else is `Unsupported`.
    fn bind_from_item(&mut self, expression: &Expression) -> Result<Flat, Unbound> {
        match expression {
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

    /// A simple `SELECT` pulled up: its relations, conditions and `VALUES` lists join the query's, and its output columns become the expressions they compute; one whose output calls a volatile function is planned apart instead, as PostgreSQL plans it.
    fn pulled_select(
        &mut self,
        select: &Select,
        relation: Option<String>,
        aliases: &[String],
    ) -> Result<Flat, Unbound> {
        let (flat, names, targets) = self.bind_select_body(select, true)?;
        if targets.iter().any(Bound::volatile) {
            let bound: BoundQuery = self.finish_select(select, flat, names, targets)?;
            return based(Source::Subquery, bound, relation, aliases);
        }
        let label: &str = relation.as_deref().unwrap_or("unnamed_subquery");
        let names: Vec<String> = renamed_names(names, aliases, label)?;
        Ok(Flat {
            scope: names
                .into_iter()
                .zip(targets)
                .map(|(name, expr)| ScopeColumn {
                    relation: relation.clone(),
                    name,
                    expr,
                    readable: true,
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
                        relation: relation.clone(),
                        name,
                        expr,
                        readable: true,
                    })
                    .collect(),
                quals: Vec::new(),
                values: Vec::new(),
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
                relation: relation.clone(),
                name,
                expr: column(index, *sql_type),
                readable: true,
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
        })
    }

    /// The relation `table` names: a common table expression in reach when it names no schema, inlined where PostgreSQL inlines it and counted as one more reference, else the table `relations` holds; `Unsupported` for none.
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
            return Err(Unbound::Unsupported);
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
                relation: relation.clone(),
                name,
                expr: column(index, sql_type.unwrap_or(plain(PgType::Text))),
                readable: sql_type.is_some(),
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
        })
    }

    /// The plan reading `flat`, whose query reads `reads`: each base relation's unused subquery outputs dropped, each condition applied once every relation it reads is joined, those reading none once before any row, every list in the order of its costs, a relation's equalities after its other conditions as PostgreSQL's equivalence classes re-add them; two equalities sharing a side, from which PostgreSQL derives other conditions, make the statement fall back. A condition PostgreSQL would push into a subquery planned apart makes the statement fall back unless that subquery computes nothing that can fail, since the engine computes it whole first; so does an unread column of a `UNION ALL` subquery that may compute something, which PostgreSQL pulls up and never computes. When that subquery is the only relation but for single rows PostgreSQL removes, its folds are skipped if the conditions prove it empty, as `relation_excluded_by_constraints` does before PostgreSQL plans it.
    pub(crate) fn input_plan(&mut self, flat: Flat, reads: &[Bound]) -> Result<Plan, Unbound> {
        let mut starts: Vec<usize> = Vec::with_capacity(flat.bases.len());
        let mut end: usize = 0;
        for base in &flat.bases {
            starts.push(end);
            end += base.width;
        }
        let owner = |index: usize| starts.iter().rposition(|start| *start <= index);
        let quals: Vec<Bound> = flat.quals.concat();
        let read: Vec<usize> = reads
            .iter()
            .chain(&quals)
            .flat_map(Bound::columns)
            .collect();
        let mut gate: Vec<Bound> = Vec::new();
        let mut restrictions: Vec<Vec<Bound>> = vec![Vec::new(); flat.bases.len()];
        let mut joins: Vec<Vec<Bound>> = vec![Vec::new(); flat.bases.len()];
        for qual in quals {
            let mut owners: Vec<usize> = qual.columns().into_iter().filter_map(owner).collect();
            owners.sort_unstable();
            owners.dedup();
            match (owners.as_slice(), qual.volatile()) {
                ([], false) => gate.push(qual),
                ([], true) => joins[flat.bases.len() - 1].push(qual),
                ([only], _) => restrictions[*only].push(qual),
                (many, _) => joins[many[many.len() - 1]].push(qual),
            }
        }
        let sides: Vec<&Bound> = restrictions
            .iter()
            .chain(&joins)
            .flatten()
            .filter_map(equivalence)
            .flatten()
            .filter(|side| !side.columns().is_empty())
            .collect();
        if sides
            .iter()
            .enumerate()
            .any(|(index, side)| sides[..index].contains(side))
        {
            self.falls_back = true;
        }
        let lone: bool = flat
            .bases
            .iter()
            .filter(|base| !matches!(base.source, Source::OneRow))
            .count()
            == 1;
        let excluded_by: Vec<Vec<Bound>> = flat.quals.clone();
        let mut plan: Option<Plan> = None;
        for (index, base) in flat.bases.into_iter().enumerate() {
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
                    if union_all && !unused.is_empty() && !query.plan.trivial() {
                        self.falls_back = true;
                    }
                    Base {
                        source: Source::Subquery(pruned(query, &unused)),
                        ..base
                    }
                }
                _ => base,
            };
            let planned_apart: bool =
                matches!(base.source, Source::Subquery(_) | Source::Materialized(_));
            let mut rows: Plan = base_plan(base);
            if let (true, Plan::Subquery(_, conditions)) = (lone, &mut rows) {
                conditions.clone_from(&excluded_by);
            }
            if planned_apart && !restrictions[index].is_empty() && !rows.trivial() {
                self.falls_back = true;
            }
            let local = |column: usize| column - start;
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
                false => Plan::Filter(Box::new(rows), by_cost(restriction)),
            };
            let joined: Plan = match plan.take() {
                None => rows,
                Some(left) => Plan::Product(Box::new(left), Box::new(rows)),
            };
            let joins: Vec<Bound> = std::mem::take(&mut joins[index]);
            plan = Some(match joins.is_empty() {
                true => joined,
                false => Plan::Filter(Box::new(joined), by_cost(joins)),
            });
        }
        let plan: Plan = plan.unwrap_or(Plan::OneRow);
        let plan: Plan = match gate.is_empty() {
            true => plan,
            false => Plan::Gate(Box::new(plan), by_cost(gate)),
        };
        Ok(plan)
    }
}

/// The most rows a base relation's source can answer.
fn base_rows(source: &Source) -> usize {
    match source {
        Source::OneRow => 1,
        Source::Table(table) => table.rows.len(),
        Source::Values(rows) => rows.len(),
        Source::Subquery(query) | Source::Materialized(query) => query.plan.row_bound(),
    }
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
            relation: relation.clone(),
            name,
            expr: column(index, *sql_type),
            readable: true,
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
    })
}
