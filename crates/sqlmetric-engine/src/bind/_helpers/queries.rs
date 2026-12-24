//! Binding queries: `SELECT` over relations joined by commas, `VALUES`, common table expressions and set operations, as PostgreSQL's parse analysis binds them. Anything else, such as a join, a grouping or a relation the engine does not hold, is `Unsupported`, so the statement falls back whole.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::TableRef;
use sqlbabel_syntax::expressions::queries::models::{Select, Subquery, Values, With};

use crate::bind::_helpers::coercion::common_type;
use crate::bind::_helpers::column_names::{column_name, identifier_name};
use crate::bind::_helpers::expressions::plain;
use crate::bind::models::{
    Binder, Bound, BoundQuery, Comparison, Expr, NamedQuery, Plan, ScopeColumn, SetOperation,
    SetParts, Unbound,
};
use crate::constants::{AMBIGUOUS_COLUMN, INVALID_COLUMN_REFERENCE, SYNTAX_ERROR};
use crate::errors::EngineError;
use crate::values::models::{PgType, SqlType};

/// The parts of `expression` when it is a set operation, none otherwise.
fn set_parts(expression: &Expression) -> Option<SetParts<'_>> {
    macro_rules! parts {
        ($node:expr, $operation:expr) => {
            SetParts {
                operation: $operation,
                left: &$node.left,
                right: &$node.right,
                with: $node.with.as_ref(),
                order_by: $node.order_by.as_ref(),
                limit: $node.limit.as_deref(),
                offset: $node.offset.as_deref(),
                foreign: $node.distribute_by.is_some()
                    || $node.sort_by.is_some()
                    || $node.cluster_by.is_some()
                    || $node.by_name
                    || $node.side.is_some()
                    || $node.kind.is_some()
                    || $node.corresponding
                    || $node.outer
                    || $node.strict
                    || !$node.on_columns.is_empty()
                    || !$node.locks.is_empty()
                    || $node.with_ties,
            }
        };
    }
    match expression {
        Expression::Union(node) => Some(parts!(node, SetOperation::Union { all: node.all })),
        Expression::Intersect(node) => {
            Some(parts!(node, SetOperation::Intersect { all: node.all }))
        }
        Expression::Except(node) => Some(parts!(node, SetOperation::Except { all: node.all })),
        _ => None,
    }
}

/// Whether `select` uses only the clauses the engine binds: its columns, relations joined by commas, `WHERE`, `ORDER BY`, `LIMIT`, `OFFSET`, `FETCH FIRST`, `DISTINCT [ON]` and `WITH`.
fn plain_select(select: &Select) -> bool {
    select.vertica.is_none()
        && select
            .from
            .as_ref()
            .is_none_or(|from| !from.expressions.is_empty())
        && select.joins.is_empty()
        && select.lateral_views.is_empty()
        && select.prewhere.is_none()
        && select.group_by.is_none()
        && select.having.is_none()
        && select.qualify.is_none()
        && select.distribute_by.is_none()
        && select.cluster_by.is_none()
        && select.sort_by.is_none()
        && select.limit_by.is_none()
        && select.top.is_none()
        && select.sample.is_none()
        && select.settings.is_none()
        && select.format.is_none()
        && select.windows.is_none()
        && select.hint.is_none()
        && select.connect.is_none()
        && select.into.is_none()
        && select.locks.is_empty()
        && select.for_xml.is_empty()
        && select.for_json.is_empty()
        && select.result_serialization.is_none()
        && select.query_collation.is_none()
        && select.query_hints.is_empty()
        && !select.total_rowcount
        && select.kind.is_none()
        && !select.table_statement
        && !select.expressions.is_empty()
}

/// Whether `table` names a relation by its name and schema alone, with an alias and column aliases at most, as PostgreSQL's plain table reference does.
fn plain_table(table: &TableRef) -> bool {
    table.catalog.is_none()
        && table.when.is_none()
        && !table.only
        && !table.final_
        && table.sample_call.is_none()
        && table.table_sample.is_none()
        && table.watermark.is_none()
        && table.options.is_empty()
        && table.hints.is_empty()
        && table.system_time.is_none()
        && table.partitions.is_empty()
        && table.identifier_func.is_none()
        && table.changes.is_none()
        && table.version.is_none()
        && !table.whole_quoted
        && table.catalog_parts.is_empty()
        && !table.schema_omitted
        && table.indexed_by.is_none()
        && !table.not_indexed
}

/// A column of `sql_type` read at `index` of the row.
pub(crate) fn column(index: usize, sql_type: SqlType) -> Bound {
    Bound {
        expr: Expr::Column(index),
        sql_type,
    }
}

impl Binder<'_> {
    /// `expression`, a query, bound with no columns of an outer query in reach. `resolved` settles an untyped output column as `text`, as PostgreSQL settles a query's columns, except a set operation's branches, which it settles by the operation's common type.
    pub(crate) fn bind_query(
        &mut self,
        expression: &Expression,
        resolved: bool,
    ) -> Result<BoundQuery, Unbound> {
        let outer: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
        let query: Result<BoundQuery, Unbound> = match expression {
            Expression::Select(select) => self.bind_select_query(select, resolved),
            Expression::Values(values) => self.bind_values(values),
            Expression::Paren(paren) => self.bind_query(&paren.this, resolved),
            _ => match set_parts(expression) {
                Some(parts) => self.bind_set_operation(&parts),
                None => Err(Unbound::Unsupported),
            },
        };
        self.scope = outer;
        query
    }

    /// `body` bound with the common table expressions of `with` in reach, each of which may read those before it; a recursive `WITH` is `Unsupported`.
    fn with_ctes<T>(
        &mut self,
        with: Option<&With>,
        body: impl FnOnce(&mut Self) -> Result<T, Unbound>,
    ) -> Result<T, Unbound> {
        let Some(with) = with else {
            return body(self);
        };
        if with.recursive || with.search.is_some() {
            return Err(Unbound::Unsupported);
        }
        let reach: usize = self.ctes.len();
        let answer = || -> Result<T, Unbound> {
            for cte in &with.ctes {
                if cte.materialized.is_some_and(|materialized| !materialized)
                    || !cte.key_expressions.is_empty()
                    || !cte.search_cycle.is_empty()
                    || !cte.key_items.is_empty()
                {
                    return Err(Unbound::Unsupported);
                }
                let query: BoundQuery = self.bind_query(&cte.this, true)?;
                let names: Vec<String> = cte.columns.iter().map(identifier_name).collect();
                let query: BoundQuery = renamed(query, &names, &identifier_name(&cte.alias))?;
                self.ctes.push(NamedQuery {
                    name: identifier_name(&cte.alias),
                    query,
                });
            }
            body(self)
        };
        let answered = answer();
        self.ctes.truncate(reach);
        answered
    }

    /// A `SELECT` bound: its relation, condition and columns, then its `DISTINCT`, `ORDER BY` and row limits.
    fn bind_select_query(
        &mut self,
        select: &Select,
        resolved: bool,
    ) -> Result<BoundQuery, Unbound> {
        if !plain_select(select) {
            return Err(Unbound::Unsupported);
        }
        self.with_ctes(select.with.as_ref(), |binder| {
            let (input, scope): (Plan, Vec<ScopeColumn>) = match &select.from {
                Some(from) => {
                    let mut joined: Option<(Plan, Vec<ScopeColumn>)> = None;
                    for relation in &from.expressions {
                        let (plan, scope) = binder.bind_relation(relation)?;
                        joined = Some(match joined {
                            None => (plan, scope),
                            Some((left, mut columns)) => {
                                let named = |column: &ScopeColumn| column.relation.clone();
                                let seen: Vec<Option<String>> = columns.iter().map(named).collect();
                                if scope
                                    .iter()
                                    .map(named)
                                    .any(|relation| relation.is_some() && seen.contains(&relation))
                                {
                                    return Err(Unbound::Unsupported);
                                }
                                columns.extend(scope);
                                (Plan::Product(Box::new(left), Box::new(plan)), columns)
                            }
                        });
                    }
                    joined.unwrap_or((Plan::OneRow, Vec::new()))
                }
                None => (Plan::OneRow, Vec::new()),
            };
            binder.scope = scope;
            let input: Plan = match &select.where_clause {
                Some(condition) => {
                    let condition: Bound = binder.bind_expression(&condition.this)?;
                    let condition: Bound = match condition.sql_type.pg_type {
                        PgType::Bool | PgType::Unknown => {
                            binder.cast_to(condition, plain(PgType::Bool))?
                        }
                        _ => return Err(Unbound::Unsupported),
                    };
                    Plan::Filter(Box::new(input), condition)
                }
                None => input,
            };
            let mut names: Vec<String> = Vec::new();
            let mut targets: Vec<Bound> = Vec::new();
            for target in &select.expressions {
                for (name, bound) in binder.bind_target(target, resolved)? {
                    names.push(name);
                    targets.push(bound);
                }
            }
            binder.finish_select(select, input, names, targets)
        })
    }

    /// The output columns `target`, an expression or a `*`, gives, each with its name; an untyped one settled as `text` when `resolved`.
    fn bind_target(
        &mut self,
        target: &Expression,
        resolved: bool,
    ) -> Result<Vec<(String, Bound)>, Unbound> {
        if let Expression::Star(star) = target {
            if star.ilike.is_some()
                || star.except.is_some()
                || star.replace.is_some()
                || star.rename.is_some()
                || star.qualified.is_some()
            {
                return Err(Unbound::Unsupported);
            }
            let relation: Option<String> = star.table.as_ref().map(identifier_name);
            let read: Vec<(usize, &ScopeColumn)> = self
                .scope
                .iter()
                .enumerate()
                .filter(|(_, column)| relation.is_none() || column.relation == relation)
                .collect();
            if read.is_empty() || read.iter().any(|(_, column)| !column.readable) {
                return Err(Unbound::Unsupported);
            }
            return Ok(read
                .into_iter()
                .map(|(index, scope_column)| {
                    (
                        scope_column.name.clone(),
                        column(index, scope_column.sql_type),
                    )
                })
                .collect());
        }
        let (expression, name): (&Expression, String) = match target {
            Expression::Alias(alias) if alias.column_aliases.is_empty() => {
                (&alias.this, identifier_name(&alias.alias))
            }
            Expression::Alias(_) => return Err(Unbound::Unsupported),
            other => (other, column_name(other)),
        };
        let bound: Bound = self.bind_expression(expression)?;
        let bound: Bound = match (&bound.expr, bound.sql_type.pg_type) {
            (Expr::Parameter(_), PgType::Unknown) => return Err(Unbound::Unsupported),
            (_, PgType::Unknown) if resolved => self.cast_to(bound, plain(PgType::Text))?,
            _ => bound,
        };
        Ok(vec![(name, bound)])
    }

    /// The relation `expression` of a `FROM` clause: its plan and the columns it gives the query, under its alias. A derived table, `VALUES`, a common table expression in reach, or a table `relations` holds; anything else is `Unsupported`.
    fn bind_relation(
        &mut self,
        expression: &Expression,
    ) -> Result<(Plan, Vec<ScopeColumn>), Unbound> {
        let (query, readable, alias, column_aliases) = match expression {
            Expression::Subquery(subquery) => (
                self.bind_derived(subquery)?,
                None,
                subquery.alias.as_ref(),
                &subquery.column_aliases,
            ),
            Expression::Values(values) => (
                self.bind_values(values)?,
                None,
                values.alias.as_ref(),
                &values.column_aliases,
            ),
            Expression::Table(table) if plain_table(table) => {
                let (query, readable) = self.table_query(table)?;
                (
                    query,
                    readable,
                    table.alias.as_ref().or(Some(&table.name)),
                    &table.column_aliases,
                )
            }
            _ => return Err(Unbound::Unsupported),
        };
        let relation: Option<String> = alias.map(identifier_name);
        let names: Vec<String> = column_aliases.iter().map(identifier_name).collect();
        let query: BoundQuery = renamed(
            query,
            &names,
            relation.as_deref().unwrap_or("unnamed_subquery"),
        )?;
        let scope: Vec<ScopeColumn> = query
            .names
            .iter()
            .zip(&query.types)
            .enumerate()
            .map(|(index, (name, sql_type))| ScopeColumn {
                relation: relation.clone(),
                name: name.clone(),
                sql_type: *sql_type,
                readable: readable
                    .as_ref()
                    .is_none_or(|readable: &Vec<bool>| readable[index]),
            })
            .collect();
        Ok((query.plan, scope))
    }

    /// The relation `table` names: a common table expression in reach when it names no schema, else the table `relations` holds, with whether the engine reads each of its columns; `Unsupported` for none.
    fn table_query(&self, table: &TableRef) -> Result<(BoundQuery, Option<Vec<bool>>), Unbound> {
        let name: String = identifier_name(&table.name);
        let schema: Option<String> = table.schema.as_ref().map(identifier_name);
        if schema.is_none()
            && let Some(named) = self.ctes.iter().rev().find(|cte| cte.name == name)
        {
            return Ok((named.query.clone(), None));
        }
        let Some(held) = self.relations.relation(schema.as_deref(), &name) else {
            return Err(Unbound::Unsupported);
        };
        let names: Vec<String> = held.columns.iter().map(|(name, _)| name.clone()).collect();
        let types: Vec<SqlType> = held
            .columns
            .iter()
            .map(|(_, sql_type)| sql_type.unwrap_or(plain(PgType::Text)))
            .collect();
        let readable: Vec<bool> = held
            .columns
            .iter()
            .map(|(_, sql_type)| sql_type.is_some())
            .collect();
        Ok((
            BoundQuery {
                names,
                types,
                plan: Plan::Table(held),
            },
            Some(readable),
        ))
    }

    /// A derived table's query, without the outer query's columns in reach, as a subquery that is not `LATERAL` reads none.
    fn bind_derived(&mut self, subquery: &Subquery) -> Result<BoundQuery, Unbound> {
        if subquery.lateral
            || subquery.order_by.is_some()
            || subquery.limit.is_some()
            || subquery.offset.is_some()
            || subquery.distribute_by.is_some()
            || subquery.sort_by.is_some()
            || subquery.cluster_by.is_some()
            || subquery.table_sample.is_some()
        {
            return Err(Unbound::Unsupported);
        }
        self.bind_query(&subquery.this, true)
    }

    /// `VALUES`: each row's expressions coerced to its column's common type, as PostgreSQL types `VALUES` lists, its columns named `column1` onwards; rows of different widths are refused with 42601.
    fn bind_values(&mut self, values: &Values) -> Result<BoundQuery, Unbound> {
        if !values.bare_rows.is_empty() || values.expressions.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let width: usize = values.expressions[0].expressions.len();
        if values
            .expressions
            .iter()
            .any(|row| row.expressions.len() != width)
        {
            return Err(Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "VALUES lists must all be the same length",
            )));
        }
        let mut rows: Vec<Vec<Bound>> = Vec::with_capacity(values.expressions.len());
        for row in &values.expressions {
            rows.push(
                row.expressions
                    .iter()
                    .map(|cell| self.bind_expression(cell))
                    .collect::<Result<_, _>>()?,
            );
        }
        let mut types: Vec<SqlType> = Vec::with_capacity(width);
        for position in 0..width {
            let cells: Vec<SqlType> = rows.iter().map(|row| row[position].sql_type).collect();
            let target: SqlType = common_type(&cells, "VALUES")?;
            for row in &mut rows {
                let cell: Bound = row[position].clone();
                row[position] = self.coerced(cell, target)?;
            }
            types.push(target);
        }
        Ok(BoundQuery {
            names: (1..=width)
                .map(|number| format!("column{number}"))
                .collect(),
            types,
            plan: Plan::Values(rows),
        })
    }

    /// A set operation: its branches bound, their columns coerced to each column's common type as PostgreSQL types set operations, then its `ORDER BY` and row limits over its output columns.
    fn bind_set_operation(&mut self, parts: &SetParts) -> Result<BoundQuery, Unbound> {
        if parts.foreign {
            return Err(Unbound::Unsupported);
        }
        self.with_ctes(parts.with, |binder| {
            let left: BoundQuery = binder.bind_query(parts.left, false)?;
            let right: BoundQuery = binder.bind_query(parts.right, false)?;
            let context: &str = match parts.operation {
                SetOperation::Union { .. } => "UNION",
                SetOperation::Intersect { .. } => "INTERSECT",
                SetOperation::Except { .. } => "EXCEPT",
            };
            if left.types.len() != right.types.len() {
                return Err(Unbound::Refused(EngineError::new(
                    SYNTAX_ERROR,
                    format!("each {context} query must have the same number of columns"),
                )));
            }
            let mut types: Vec<SqlType> = Vec::with_capacity(left.types.len());
            for (left_type, right_type) in left.types.iter().zip(&right.types) {
                types.push(common_type(&[*left_type, *right_type], context)?);
            }
            let left_plan: Plan = binder.coerced_plan(left.plan, &left.types, &types)?;
            let right_plan: Plan = binder.coerced_plan(right.plan, &right.types, &types)?;
            let comparisons: Vec<Comparison> = binder.comparisons(&types)?;
            let plan: Plan = Plan::SetOperation(
                parts.operation,
                Box::new(left_plan),
                Box::new(right_plan),
                comparisons,
            );
            let query: BoundQuery = BoundQuery {
                names: left.names,
                types,
                plan,
            };
            binder.finish_set_operation(query, parts)
        })
    }

    /// `plan`, whose columns are of `from` types, with each column coerced to the `to` type in its place.
    fn coerced_plan(
        &mut self,
        plan: Plan,
        from: &[SqlType],
        to: &[SqlType],
    ) -> Result<Plan, Unbound> {
        if from == to {
            return Ok(plan);
        }
        let targets: Vec<Bound> = from
            .iter()
            .zip(to)
            .enumerate()
            .map(|(index, (from, to))| self.coerced(column(index, *from), *to))
            .collect::<Result<_, _>>()?;
        Ok(Plan::Project(Box::new(plan), targets))
    }

    /// The `<` comparison of each column of `types`, as sorts and set operations compare them; `Unsupported` for a type with no `<` the engine computes.
    pub(crate) fn comparisons(&mut self, types: &[SqlType]) -> Result<Vec<Comparison>, Unbound> {
        types
            .iter()
            .enumerate()
            .map(|(index, sql_type)| {
                let less: Bound =
                    self.call("<", vec![column(0, *sql_type), column(1, *sql_type)], true)?;
                Ok(Comparison {
                    column: index,
                    less,
                })
            })
            .collect()
    }

    /// The column of the scope `name`, qualified by `relation` when given, reads: refused with 42702 when several do; `Unsupported` when none does, since it may name a column of an outer query or a relation the engine does not hold, or when it is a column the engine does not read.
    pub(crate) fn scope_column(
        &self,
        relation: Option<&str>,
        name: &str,
    ) -> Result<Bound, Unbound> {
        let mut found = self.scope.iter().enumerate().filter(|(_, column)| {
            column.name == name
                && relation.is_none_or(|relation| column.relation.as_deref() == Some(relation))
        });
        match (found.next(), found.next()) {
            (Some((index, scope_column)), None) if scope_column.readable => {
                Ok(column(index, scope_column.sql_type))
            }
            (Some(_), None) => Err(Unbound::Unsupported),
            (Some(_), Some(_)) => Err(Unbound::Refused(EngineError::new(
                AMBIGUOUS_COLUMN,
                format!("column reference \"{name}\" is ambiguous"),
            ))),
            (None, _) => Err(Unbound::Unsupported),
        }
    }
}

/// `query` with its first columns renamed to `names`, as a relation's column aliases rename them: more names than columns are refused with 42P10, naming `relation`.
fn renamed(mut query: BoundQuery, names: &[String], relation: &str) -> Result<BoundQuery, Unbound> {
    if names.len() > query.names.len() {
        return Err(Unbound::Refused(EngineError::new(
            INVALID_COLUMN_REFERENCE,
            format!(
                "table \"{relation}\" has {} columns available but {} columns specified",
                query.names.len(),
                names.len()
            ),
        )));
    }
    for (position, name) in names.iter().enumerate() {
        query.names[position] = name.clone();
    }
    Ok(query)
}
