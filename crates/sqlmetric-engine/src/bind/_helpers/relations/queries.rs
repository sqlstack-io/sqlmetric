//! Binding queries: `SELECT` over joined relations, grouped or not, `VALUES`, common table expressions and set operations, as PostgreSQL's parse analysis binds them. Anything else, such as a relation the engine does not hold, is `Unsupported`, so the statement is refused with 0A000.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::TableRef;
use sqlbabel_syntax::expressions::queries::models::{Select, Values, With};

use crate::bind::_helpers::relations::grouped::{calls_aggregate, var_scope};
use crate::bind::_helpers::relations::set_projection::{refuse_set_returning, returns_set};
use crate::bind::_helpers::scalars::coercion::common_type;
use crate::bind::_helpers::scalars::column_names::{column_name, identifier_name};
use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    AggregateContext, Base, Binder, Bound, BoundQuery, Comparison, CteRole, Expr, Flat, Fold,
    Grouping, NamedQuery, Plan, QueryFolds, RecursiveUnion, ScopeColumn, SetOperation, SetParts,
    Source, Unbound,
};
use crate::constants::{
    AMBIGUOUS_COLUMN, DATATYPE_MISMATCH, INFORMATION_SCHEMA, INVALID_COLUMN_REFERENCE,
    INVALID_RECURSION, SYNTAX_ERROR, UNDEFINED_COLUMN, UNDEFINED_TABLE, UNLISTED_COLUMN_NAMES,
};
use crate::errors::EngineError;
use crate::eval::main::evaluate::evaluate;
use crate::eval::models::Inputs;
use crate::values::main::type_facts::type_facts;
use crate::values::models::{PgType, Session, SqlType, Value};

/// Whether `statement` is other than a query that only reads rows: neither a `SELECT` without `INTO`, `VALUES`, nor a set operation of them, in parentheses or not.
pub(crate) fn writes(statement: &Expression) -> bool {
    match statement {
        Expression::Select(select) => select.into.is_some(),
        Expression::Values(_) => false,
        Expression::Paren(paren) => writes(&paren.this),
        other => set_parts(other).is_none(),
    }
}

/// The parts of `expression` when it is a set operation, none otherwise.
pub(crate) fn set_parts(expression: &Expression) -> Option<SetParts<'_>> {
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

/// Whether `select` uses only the clauses the engine binds: its columns, its `FROM` relations and joins, `WHERE`, `GROUP BY`, `HAVING`, `ORDER BY`, `LIMIT`, `OFFSET`, `FETCH FIRST`, `DISTINCT [ON]` and `WITH`.
pub(crate) fn plain_select(select: &Select) -> bool {
    select.vertica.is_none()
        && select
            .from
            .as_ref()
            .is_none_or(|from| !from.expressions.is_empty())
        && select.lateral_views.is_empty()
        && select.prewhere.is_none()
        && select.qualify.is_none()
        && select.distribute_by.is_none()
        && select.cluster_by.is_none()
        && select.sort_by.is_none()
        && select.limit_by.is_none()
        && select.top.is_none()
        && select.sample.is_none()
        && select.settings.is_none()
        && select.format.is_none()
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
pub(crate) fn plain_table(table: &TableRef) -> bool {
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
        let var_constants: Vec<bool> = std::mem::take(&mut self.var_constants);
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
        self.var_constants = var_constants;
        query
    }

    /// `body` bound with the common table expressions of `with` in reach, each of which may read those before it, then the expressions PostgreSQL plans apart before the query: those of each one it materializes and some reference reads. A common table expression read once, neither recursive or `NOT MATERIALIZED`, and calling no volatile function, is inlined where it is read, as PostgreSQL inlines it; telling which are read once binds `body` a second time.
    fn with_ctes(
        &mut self,
        with: Option<&With>,
        body: impl Fn(&mut Self) -> Result<BoundQuery, Unbound>,
    ) -> Result<BoundQuery, Unbound> {
        let Some(with) = with else {
            return body(self);
        };
        if with.search.is_some() {
            return Err(Unbound::Unsupported);
        }
        let reach: usize = self.ctes.len();
        let state: (Vec<Option<PgType>>, Option<usize>, bool) =
            (self.parameters.clone(), self.first_parameter, self.declined);
        let mut inlined: Vec<String> = Vec::new();
        loop {
            let answer: Result<BoundQuery, Unbound> = self.bind_with(with, &inlined, &body);
            let named: Vec<NamedQuery> = self.ctes.split_off(reach);
            let mut query: BoundQuery = answer?;
            if named.iter().any(recomputed_apart) {
                return Err(Unbound::Unsupported);
            }
            let read_once: Vec<String> = named
                .iter()
                .filter(|cte| {
                    cte.role == CteRole::Plain
                        && !cte.inline
                        && match cte.materialized {
                            Some(materialized) => !materialized,
                            None => cte.references == 1,
                        }
                        && !cte
                            .query
                            .plan
                            .expressions()
                            .into_iter()
                            .any(Bound::volatile)
                })
                .map(|cte| cte.name.clone())
                .collect();
            if read_once.is_empty() {
                let mut first: Vec<Fold> = named
                    .into_iter()
                    .filter(|cte| !cte.inline && cte.references > 0)
                    .flat_map(|cte| cte.query.ordered_folds())
                    .collect();
                first.append(&mut query.folds.first);
                query.folds.first = first;
                return Ok(query);
            }
            inlined.extend(read_once);
            (self.parameters, self.first_parameter, self.declined) = state.clone();
        }
    }

    /// The common table expressions of `with` bound and put in reach, those named in `inlined` to be inlined where read, then `body` bound. Under `WITH RECURSIVE`, each may read itself, and one reading another bound after it is `Unsupported`.
    fn bind_with(
        &mut self,
        with: &With,
        inlined: &[String],
        body: &impl Fn(&mut Self) -> Result<BoundQuery, Unbound>,
    ) -> Result<BoundQuery, Unbound> {
        if with.recursive {
            let later: Vec<NamedQuery> = with
                .ctes
                .iter()
                .map(|cte| later_cte(identifier_name(&cte.alias), (&cte.this, self.ctes.len())))
                .collect();
            self.ctes.extend(later);
        }
        for cte in &with.ctes {
            if !cte.key_expressions.is_empty()
                || !cte.search_cycle.is_empty()
                || !cte.key_items.is_empty()
            {
                return Err(Unbound::Unsupported);
            }
            let name: String = identifier_name(&cte.alias);
            let columns: Vec<String> = cte.columns.iter().map(identifier_name).collect();
            let reach: usize = self.ctes.len();
            let outer: Vec<ScopeColumn> = std::mem::take(&mut self.scope);
            let query: Result<(BoundQuery, CteRole), Unbound> = match with.recursive {
                true => self.bind_recursive(&cte.this, &name, &columns),
                false => self
                    .bind_query(&cte.this, true)
                    .map(|query| (query, CteRole::Plain)),
            };
            self.scope = outer;
            let (mut query, role): (BoundQuery, CteRole) = query?;
            query.names = renamed_names(query.names, &columns, &name)?;
            self.ctes.push(NamedQuery {
                inline: inlined.contains(&name),
                name,
                query,
                definition: cte.this.clone(),
                columns,
                reach,
                references: 0,
                materialized: cte.materialized,
                role,
            });
        }
        body(self)
    }

    /// A common table expression of a `WITH RECURSIVE`, `definition`, named `name` with the column names `columns`, bound as PostgreSQL's parse analysis binds it: when it is `non_recursive UNION [ALL] recursive` and its recursive term reads it, as a recursive query whose columns are of its non-recursive term's types, refused with 42804 when the recursive term widens one; otherwise as any common table expression. Its recursive term must read it once, in its `FROM`, beneath no set operation or outer join, else it is `Unsupported`, where PostgreSQL refuses most such forms with 42P19; beneath an aggregate call it is refused with 42P19, as PostgreSQL refuses it. A sort, limit, `DISTINCT`, grouping or window over it applies to each step's rows, as in PostgreSQL.
    fn bind_recursive(
        &mut self,
        definition: &Expression,
        name: &str,
        columns: &[String],
    ) -> Result<(BoundQuery, CteRole), Unbound> {
        let parts: SetParts = match set_parts(definition) {
            Some(
                parts @ SetParts {
                    operation: SetOperation::Union { .. },
                    with: None,
                    order_by: None,
                    limit: None,
                    offset: None,
                    foreign: false,
                    ..
                },
            ) => parts,
            _ => {
                return self
                    .bind_query(definition, true)
                    .map(|query| (query, CteRole::Plain));
            }
        };
        let all: bool = parts.operation == (SetOperation::Union { all: true });
        let state: (Vec<Option<PgType>>, Option<usize>, bool) =
            (self.parameters.clone(), self.first_parameter, self.declined);
        let left: BoundQuery = self.bind_query(parts.left, true)?;
        let work_table: usize = self.ctes.len();
        self.ctes.push(NamedQuery {
            name: name.to_owned(),
            query: BoundQuery {
                names: renamed_names(left.names.clone(), columns, name)?,
                types: left.types.clone(),
                plan: Plan::WorkTable(work_table, left.types.clone()),
                folds: QueryFolds::default(),
                prunable: Vec::new(),
                trimmed: false,
            },
            definition: definition.clone(),
            columns: columns.to_vec(),
            reach: work_table,
            references: 0,
            inline: false,
            materialized: None,
            role: CteRole::WorkTable,
        });
        let right: Result<BoundQuery, Unbound> = self.bind_query(parts.right, false);
        let references: usize = self.ctes.pop().map_or(0, |cte| cte.references);
        let right: BoundQuery = right?;
        if references == 0 {
            (self.parameters, self.first_parameter, self.declined) = state;
            return self
                .bind_query(definition, true)
                .map(|query| (query, CteRole::Plain));
        }
        if references != 1 || work_table_reads(&right.plan, work_table)? != (1, 1) {
            return Err(Unbound::Unsupported);
        }
        if left.types.len() != right.types.len() {
            return Err(Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "each UNION query must have the same number of columns",
            )));
        }
        for (index, (left_type, right_type)) in left.types.iter().zip(&right.types).enumerate() {
            let overall: SqlType = common_type(&[*left_type, *right_type], "UNION")?;
            if overall.pg_type != left_type.pg_type {
                return Err(Unbound::Refused(EngineError::new(
                    DATATYPE_MISMATCH,
                    format!(
                        "recursive query \"{name}\" column {} has type {} in non-recursive term but type {} overall",
                        index + 1,
                        type_facts(left_type.pg_type).name,
                        type_facts(overall.pg_type).name
                    ),
                )));
            }
            if let (Some(domain), None, false) = (
                left_type.domain,
                overall.domain,
                matches!(left_type.pg_type, PgType::Array(_)),
            ) {
                return Err(Unbound::Refused(EngineError::new(
                    DATATYPE_MISMATCH,
                    format!(
                        "recursive query \"{name}\" column {} has type {INFORMATION_SCHEMA}.{} in non-recursive term but type {} overall",
                        index + 1,
                        domain.name(),
                        type_facts(overall.pg_type).name
                    ),
                )));
            }
            if overall != *left_type || overall.domain != left_type.domain {
                return Err(Unbound::Unsupported);
            }
        }
        let recursive: Plan = self.coerced_plan(right.plan.clone(), &right.types, &left.types)?;
        let comparisons: Vec<Comparison> = match all {
            true => Vec::new(),
            false => self.comparisons(&left.types)?,
        };
        let folds: QueryFolds = QueryFolds {
            last: [left.ordered_folds(), right.ordered_folds()].concat(),
            ..QueryFolds::default()
        };
        let plan: Plan = Plan::RecursiveUnion(Box::new(RecursiveUnion {
            work_table,
            types: left.types.clone(),
            all,
            non_recursive: left.plan,
            recursive,
            comparisons,
        }));
        let query: BoundQuery = BoundQuery {
            names: left.names,
            types: left.types,
            plan,
            folds,
            prunable: Vec::new(),
            trimmed: false,
        };
        Ok((query, CteRole::Recursive))
    }

    /// A `SELECT` bound: its relations, condition and columns, then its `DISTINCT`, `ORDER BY` and row limits.
    fn bind_select_query(
        &mut self,
        select: &Select,
        resolved: bool,
    ) -> Result<BoundQuery, Unbound> {
        if !plain_select(select) {
            return Err(Unbound::Unsupported);
        }
        let outer = std::mem::take(&mut self.named_windows);
        let outer_dropped: Vec<Bound> = std::mem::take(&mut self.dropped);
        let outer_settled: Vec<Bound> = std::mem::take(&mut self.settled_groups);
        let outer_written: Vec<(Expression, Bound)> = std::mem::take(&mut self.written_sublinks);
        let query = self.with_ctes(select.with.as_ref(), |binder| {
            let (flat, names, targets) = binder.bind_select_body(select, resolved)?;
            binder.finish_select(select, flat, names, targets)
        });
        self.named_windows = outer;
        self.dropped = outer_dropped;
        self.settled_groups = outer_settled;
        self.written_sublinks = outer_written;
        query
    }

    /// A `SELECT`'s relations, flattened, with its `WHERE` added as one more `AND` list, and its output columns, each named; for a grouped `SELECT`, one with `GROUP BY`, `HAVING` or an aggregate call in its output, its grouping as well, and its output columns over references to the columns in scope, which stay in reach as such; otherwise the columns its relations give stay in reach. Its parts are bound in PostgreSQL's order: relations, output columns, `WHERE`, `HAVING`, then `GROUP BY`.
    pub(crate) fn bind_select_body(
        &mut self,
        select: &Select,
        resolved: bool,
    ) -> Result<(Flat, Vec<String>, Vec<Bound>), Unbound> {
        let context: AggregateContext = self.aggregates;
        let body = self.select_body(select, resolved);
        self.aggregates = context;
        body
    }

    /// `bind_select_body`'s work, the aggregate context aside.
    fn select_body(
        &mut self,
        select: &Select,
        resolved: bool,
    ) -> Result<(Flat, Vec<String>, Vec<Bound>), Unbound> {
        self.aggregates = AggregateContext::Refused("JOIN conditions");
        let mut flat: Flat = match &select.from {
            Some(from) => self.bind_from(&from.expressions, &select.joins)?,
            None => Flat {
                bases: vec![Base {
                    source: Source::OneRow,
                    width: 0,
                }],
                ..Flat::default()
            },
        };
        self.aggregates = AggregateContext::Allowed;
        let mut grouped: bool = select.group_by.is_some() || select.having.is_some();
        let mut output: (Vec<String>, Vec<Bound>) = (Vec::new(), Vec::new());
        if !grouped {
            self.scope = flat.scope.clone();
            self.bind_named_windows(select.windows.as_ref())?;
            output = self.bind_targets(select, resolved)?;
            grouped = output.1.iter().chain(&self.dropped).any(calls_aggregate);
            self.dropped.clear();
        }
        if grouped {
            self.scope = var_scope(&flat.scope);
            self.var_constants = flat
                .scope
                .iter()
                .map(|each| pulled_up_constant(&each.expr))
                .collect();
            self.bind_named_windows(select.windows.as_ref())?;
            self.written_sublinks.clear();
            output = self.bind_targets(select, resolved)?;
        }
        let in_scope: Vec<ScopeColumn> = std::mem::replace(&mut self.scope, flat.scope.clone());
        let var_constants: Vec<bool> = std::mem::take(&mut self.var_constants);
        self.aggregates = AggregateContext::Refused("WHERE");
        if let Some(condition) = &select.where_clause {
            let condition: Bound = self.bind_expression(&condition.this)?;
            refuse_set_returning(&condition, "WHERE")?;
            let condition: Bound = match condition.sql_type.pg_type {
                PgType::Bool | PgType::Unknown => self.cast_to(condition, plain(PgType::Bool))?,
                _ => return Err(Unbound::Unsupported),
            };
            flat.quals.push(conjuncts(condition, &self.session));
        }
        self.scope = in_scope;
        self.var_constants = var_constants;
        if grouped {
            self.aggregates = AggregateContext::Having;
            let having: Option<Bound> = match &select.having {
                Some(having) => {
                    let condition: Bound = self.bind_expression(&having.this)?;
                    match condition.sql_type.pg_type {
                        PgType::Bool | PgType::Unknown => {
                            Some(self.cast_to(condition, plain(PgType::Bool))?)
                        }
                        _ => return Err(Unbound::Unsupported),
                    }
                }
                None => None,
            };
            let groups: Vec<Bound> = self.bind_groups(select, &output.0, &output.1)?;
            flat.grouping = Some(Grouping { groups, having });
        }
        Ok((flat, output.0, output.1))
    }

    /// A `SELECT`'s output columns, each named; an untyped one settled as `text` when `resolved`.
    fn bind_targets(
        &mut self,
        select: &Select,
        resolved: bool,
    ) -> Result<(Vec<String>, Vec<Bound>), Unbound> {
        let mut names: Vec<String> = Vec::new();
        let mut targets: Vec<Bound> = Vec::new();
        for target in &select.expressions {
            for (name, bound) in self.bind_target(target, resolved)? {
                names.push(name);
                targets.push(bound);
            }
        }
        Ok((names, targets))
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
                .filter(|(_, column)| match &relation {
                    None => !column.qualified_only,
                    Some(_) => column.relation == relation,
                })
                .collect();
            if read.is_empty() || read.iter().any(|(_, column)| !column.readable) {
                return Err(Unbound::Unsupported);
            }
            return Ok(read
                .into_iter()
                .map(|(_, scope_column)| (scope_column.name.clone(), scope_column.expr.clone()))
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

    /// `VALUES`: each row's expressions coerced to its column's common type, as PostgreSQL types `VALUES` lists, its columns named `column1` onwards; rows of different widths are refused with 42601.
    pub(crate) fn bind_values(&mut self, values: &Values) -> Result<BoundQuery, Unbound> {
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
        let context: AggregateContext = self.aggregates;
        self.aggregates = AggregateContext::Refused("VALUES");
        let mut rows: Vec<Vec<Bound>> = Vec::with_capacity(values.expressions.len());
        for row in &values.expressions {
            let cells: Result<Vec<Bound>, Unbound> = row
                .expressions
                .iter()
                .map(|cell| self.bind_expression(cell))
                .collect();
            match cells {
                Ok(cells) => rows.push(cells),
                Err(failure) => {
                    self.aggregates = context;
                    return Err(failure);
                }
            }
        }
        self.aggregates = context;
        if rows.iter().flatten().any(returns_set) {
            return Err(Unbound::Unsupported);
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
        let folds: QueryFolds = QueryFolds {
            values: vec![rows.concat()],
            ..QueryFolds::default()
        };
        Ok(BoundQuery {
            names: (1..=width)
                .map(|number| format!("column{number}"))
                .collect(),
            types,
            plan: Plan::Values(rows),
            folds,
            prunable: Vec::new(),
            trimmed: false,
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
            let branch_folds: Vec<Fold> = [left.ordered_folds(), right.ordered_folds()].concat();
            let left_plan: Plan = binder.coerced_plan(left.plan, &left.types, &types)?;
            let right_plan: Plan = binder.coerced_plan(right.plan, &right.types, &types)?;
            let comparisons: Vec<Comparison> = binder.comparisons(&types)?;
            let plan: Plan = Plan::SetOperation(
                parts.operation,
                Box::new(left_plan),
                Box::new(right_plan),
                comparisons,
            );
            let folds: QueryFolds = QueryFolds {
                last: branch_folds,
                ..QueryFolds::default()
            };
            let query: BoundQuery = BoundQuery {
                names: left.names,
                types,
                plan,
                folds,
                prunable: Vec::new(),
                trimmed: false,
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

    /// The column `name`, qualified by `relation` when given and by its `schema` too when given, reads: one of the scope's, else one of the query around the subquery being bound, read as `Expr::Outer`, as PostgreSQL's parse analysis looks in each enclosing query in turn, a column of a query two levels out or more passed down through each query between as one that query reads from the query around it, as PostgreSQL passes it as a parameter; an outer column computing a constant is that constant, as PostgreSQL's pull-up writes it. Refused with 42702 when several columns of the first query holding one match; Refused with 42703 when no query holding a relation has the column, or the first holding a relation named `relation` lacks it, where PostgreSQL's `refnameNamespaceItem` stops, and with 42P01 when no query holds a relation named `relation`; every relation the engine holds lists all its columns. `Unsupported` for a whole-row reference, a system column or keyword (`missing_column`), a schema-qualified name no relation of its schema in scope answers, a column the engine does not read, or a grouped query's column pulled up as a constant, which the engine does not write into the subquery.
    pub(crate) fn scope_column(
        &mut self,
        schema: Option<&str>,
        relation: Option<&str>,
        name: &str,
    ) -> Result<Bound, Unbound> {
        if let Some(found) = matched_column(&self.scope, (schema, relation), name)? {
            self.read_levels.push(self.outer.len());
            return Ok(found);
        }
        if holds_relation(&self.scope, (schema, relation)) {
            return Err(missing_column(schema, relation, name));
        }
        let mut held: Option<(usize, Bound)> = None;
        for (index, outer) in self.outer.iter().enumerate().rev() {
            let Some(found) = matched_column(&outer.columns, (schema, relation), name)? else {
                if holds_relation(&outer.columns, (schema, relation)) {
                    return Err(missing_column(schema, relation, name));
                }
                continue;
            };
            self.read_levels.push(index);
            if pulled_up_constant(&found) {
                return Ok(found);
            }
            if let Expr::Column(column) = found.expr
                && outer.var_constants.get(column) == Some(&true)
            {
                return Err(Unbound::Unsupported);
            }
            held = Some((index, found));
            break;
        }
        if let Some((holder, found)) = held {
            let mut relayed: Bound = found;
            for outer in &mut self.outer[holder..] {
                let index: usize = match outer.reads.iter().position(|read| *read == relayed) {
                    Some(index) => index,
                    None => {
                        outer.reads.push(relayed.clone());
                        outer.reads.len() - 1
                    }
                };
                relayed = Bound {
                    expr: Expr::Outer(index),
                    sql_type: relayed.sql_type,
                };
            }
            return Ok(relayed);
        }
        let whole_row: bool = relation.is_none()
            && (holds_relation(&self.scope, (None, Some(name)))
                || self
                    .outer
                    .iter()
                    .any(|outer| holds_relation(&outer.columns, (None, Some(name)))));
        match (schema, relation) {
            (None, Some(relation)) => Err(Unbound::Refused(EngineError::new(
                UNDEFINED_TABLE,
                format!("missing FROM-clause entry for table \"{relation}\""),
            ))),
            (None, None) if !whole_row => Err(missing_column(None, None, name)),
            _ => Err(Unbound::Unsupported),
        }
    }
}

/// PostgreSQL's 42703 for `name`, a column no relation in scope has, qualified by `relation` when the query named one; a system column or a keyword PostgreSQL reads as a function, which no relation lists, is `Unsupported`, as is a name qualified by a schema.
fn missing_column(schema: Option<&str>, relation: Option<&str>, name: &str) -> Unbound {
    if schema.is_some() || UNLISTED_COLUMN_NAMES.contains(&name) {
        return Unbound::Unsupported;
    }
    Unbound::Refused(EngineError::new(
        UNDEFINED_COLUMN,
        match relation {
            Some(relation) => format!("column {relation}.{name} does not exist"),
            None => format!("column \"{name}\" does not exist"),
        },
    ))
}

/// Whether `found`, the expression an outer column computes, reads no row: a column of a one-row `VALUES` or a subquery's constant, which PostgreSQL's pull-up writes into the subquery reading it, where its planner folds it.
pub(crate) fn pulled_up_constant(found: &Bound) -> bool {
    found.descendants().iter().all(|each| {
        !matches!(
            each.expr,
            Expr::Column(_)
                | Expr::Outer(_)
                | Expr::Aggregate(_)
                | Expr::Sublink(_)
                | Expr::Window(_)
        )
    })
}

/// Whether `scope` holds a column of a relation named `relation`, of `schema` when given; false for an unqualified name.
fn holds_relation(scope: &[ScopeColumn], (schema, relation): (Option<&str>, Option<&str>)) -> bool {
    relation.is_some_and(|relation| {
        scope.iter().any(|column| {
            column.relation.as_deref() == Some(relation)
                && schema.is_none_or(|schema| column.schema.as_deref() == Some(schema))
        })
    })
}

/// The expression of the column of `scope` that `name`, qualified by `relation` and `schema` when given, reads; none when no column matches. Refused with 42702 when several do; `Unsupported` when the one that does is a column the engine does not read.
fn matched_column(
    scope: &[ScopeColumn],
    (schema, relation): (Option<&str>, Option<&str>),
    name: &str,
) -> Result<Option<Bound>, Unbound> {
    let mut found = scope.iter().filter(|column| {
        column.name == name
            && schema.is_none_or(|schema| column.schema.as_deref() == Some(schema))
            && match relation {
                None => !column.qualified_only,
                Some(relation) => column.relation.as_deref() == Some(relation),
            }
    });
    match (found.next(), found.next()) {
        (Some(scope_column), None) if scope_column.readable => Ok(Some(scope_column.expr.clone())),
        (Some(_), None) => Err(Unbound::Unsupported),
        (Some(_), Some(_)) => Err(Unbound::Refused(EngineError::new(
            AMBIGUOUS_COLUMN,
            format!("column reference \"{name}\" is ambiguous"),
        ))),
        (None, _) => Ok(None),
    }
}

/// `names` with the first renamed to `aliases`, as a relation's column aliases rename them: more aliases than columns are refused with 42P10, naming `relation`.
pub(crate) fn renamed_names(
    mut names: Vec<String>,
    aliases: &[String],
    relation: &str,
) -> Result<Vec<String>, Unbound> {
    if aliases.len() > names.len() {
        return Err(Unbound::Refused(EngineError::new(
            INVALID_COLUMN_REFERENCE,
            format!(
                "table \"{relation}\" has {} columns available but {} columns specified",
                names.len(),
                aliases.len()
            ),
        )));
    }
    for (position, alias) in aliases.iter().enumerate() {
        names[position] = alias.clone();
    }
    Ok(names)
}

/// `condition`, a `WHERE`, `ON` or `HAVING` condition, as PostgreSQL 17's planner flattens it into an `AND` list: its `AND`s, `OR`s and `NOT`s simplified as `eval_const_expressions` simplifies them (`simplified`), then canonicalized as `canonicalize_qual` canonicalizes a qualification (`qualified`), then each operand of its top `AND`, in order. So `(EXISTS (...) AND 10/x <> 0) OR false` gives two conditions, which the plan orders by cost as PostgreSQL's `order_qual_clauses` does. A subquery the written condition holds anywhere but in its tree of `AND`s, or under a `NOT` there, is marked `kept`, since `pull_up_sublinks` looks only there, before any folding: in `false OR (... AND EXISTS (...))` the `EXISTS` stays a subplan.
pub(crate) fn conjuncts(condition: Bound, session: &Session) -> Vec<Bound> {
    let written: Vec<usize> = pulled_up_slots(&condition);
    operands(qualified(simplified(condition, session)), Junction::And)
        .into_iter()
        .map(|operand| kept_unless_written(operand, &written))
        .collect()
}

/// The slot of each subquery `pull_up_sublinks` may pull up from `condition` as written: an operand of its tree of `AND`s, or a `NOT` of one.
fn pulled_up_slots(condition: &Bound) -> Vec<usize> {
    match &condition.expr {
        Expr::And(left, right) => [pulled_up_slots(left), pulled_up_slots(right)].concat(),
        Expr::Sublink(sublink) => vec![sublink.slot],
        Expr::Not(inner) => match &inner.expr {
            Expr::Sublink(sublink) => vec![sublink.slot],
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `operand`, an operand of a folded condition's top `AND`, with its subquery, or that of its `NOT`, marked `kept` when `written` does not list its slot.
fn kept_unless_written(mut operand: Bound, written: &[usize]) -> Bound {
    let sublink = match &mut operand.expr {
        Expr::Sublink(sublink) => sublink,
        Expr::Not(inner) => match &mut inner.expr {
            Expr::Sublink(sublink) => sublink,
            _ => return operand,
        },
        _ => return operand,
    };
    if !written.contains(&sublink.slot) {
        sublink.kept = true;
    }
    operand
}

/// An `AND` or an `OR`.
#[derive(Clone, Copy, PartialEq)]
enum Junction {
    And,
    Or,
}

/// Each operand of `condition`'s tree of `junction`s, in order; `condition` alone when it is no `junction`.
fn operands(condition: Bound, junction: Junction) -> Vec<Bound> {
    let truth: SqlType = condition.sql_type;
    match (junction, condition.expr) {
        (Junction::And, Expr::And(left, right)) | (Junction::Or, Expr::Or(left, right)) => {
            [operands(*left, junction), operands(*right, junction)].concat()
        }
        (_, expr) => vec![Bound {
            expr,
            sql_type: truth,
        }],
    }
}

/// `operands`, at least one, joined by `junction`s from the left, typed `truth`, so they are computed in order.
fn joined(operands: Vec<Bound>, junction: Junction, truth: SqlType) -> Bound {
    let mut operands = operands.into_iter();
    let first: Bound = operands
        .next()
        .unwrap_or_else(|| truth_constant(Some(true), truth));
    operands.fold(first, |left, right| Bound {
        expr: match junction {
            Junction::And => Expr::And(Box::new(left), Box::new(right)),
            Junction::Or => Expr::Or(Box::new(left), Box::new(right)),
        },
        sql_type: truth,
    })
}

/// The boolean constant `value`, NULL for none, typed `truth`.
fn truth_constant(value: Option<bool>, truth: SqlType) -> Bound {
    Bound {
        expr: Expr::Constant(value.map_or(Value::Null, Value::Bool)),
        sql_type: truth,
    }
}

/// What `bound` folds to before any row is read, as PostgreSQL's planner folds an expression reading no column, parameter or subquery.
enum Folded {
    /// It reads a row, so it is computed per row.
    Unknown,
    /// Its fold fails, which PostgreSQL raises while it plans the statement.
    Raises,
    /// It folds to true, false or NULL (`None`).
    Truth(Option<bool>),
}

/// What `bound` folds to, as `Folded` says.
fn folded_truth(bound: &Bound, session: &Session) -> Folded {
    let inputs: Inputs = Inputs {
        parameters: &[],
        row: &[],
        sublinks: None,
    };
    let reads_parameter: bool = bound
        .descendants()
        .iter()
        .any(|each| matches!(each.expr, Expr::Parameter(_)));
    if !foldable(bound) || reads_parameter {
        return Folded::Unknown;
    }
    match evaluate(bound, &inputs, session) {
        Ok(Value::Bool(value)) => Folded::Truth(Some(value)),
        Ok(Value::Null) => Folded::Truth(None),
        Ok(_) => Folded::Unknown,
        Err(_) => Folded::Raises,
    }
}

/// `condition` with its `AND`s, `OR`s and `NOT`s simplified as PostgreSQL 17's `eval_const_expressions` simplifies them, from the inside out: a `NOT` of an `AND` or `OR` pushed through it as `negate_clause` does, and of a `NOT` dropped; nested `AND`s and `OR`s flattened; an operand folding to false dropped from an `OR` and to true from an `AND`, NULL kept once, at the end; an `OR` with an operand folding to true, or an `AND` with one folding to false, becoming that constant, whatever the operands after it compute. An operand whose fold fails before then becomes the whole condition, so the plan's folds raise its error before any row, as PostgreSQL raises it while it simplifies the operands in order: `1/0 = 1 AND false` raises, `false AND 1/0 = 1` is false.
fn simplified(condition: Bound, session: &Session) -> Bound {
    let truth: SqlType = condition.sql_type;
    let junction: Junction = match &condition.expr {
        Expr::And(..) => Junction::And,
        Expr::Or(..) => Junction::Or,
        Expr::Not(inner) => match &inner.expr {
            Expr::And(..) | Expr::Or(..) | Expr::Not(_) => {
                return simplified(negated(condition), session);
            }
            _ => return condition,
        },
        _ => return condition,
    };
    let (deciding, dropped): (bool, bool) = match junction {
        Junction::And => (false, true),
        Junction::Or => (true, false),
    };
    let mut kept: Vec<Bound> = Vec::new();
    let mut null: bool = false;
    for operand in operands(condition, junction) {
        for each in operands(simplified(operand, session), junction) {
            match folded_truth(&each, session) {
                Folded::Truth(Some(value)) if value == deciding => {
                    return truth_constant(Some(deciding), truth);
                }
                Folded::Truth(Some(_)) => {}
                Folded::Truth(None) => null = true,
                Folded::Raises => return each,
                Folded::Unknown => kept.push(each),
            }
        }
    }
    if null {
        kept.push(truth_constant(None, truth));
    }
    match kept.len() {
        0 => truth_constant(Some(dropped), truth),
        _ => joined(kept, junction, truth),
    }
}

/// `condition`, a `NOT`, with the negation pushed one level into its operand as PostgreSQL's `negate_clause` pushes it: `NOT (a AND b)` as `NOT a OR NOT b`, `NOT (a OR b)` as `NOT a AND NOT b`, `NOT NOT a` as `a`.
fn negated(condition: Bound) -> Bound {
    let truth: SqlType = condition.sql_type;
    let Expr::Not(inner) = condition.expr else {
        return condition;
    };
    let not = |operand: Bound| Bound {
        expr: Expr::Not(Box::new(operand)),
        sql_type: truth,
    };
    match inner.expr {
        Expr::And(left, right) => Bound {
            expr: Expr::Or(Box::new(not(*left)), Box::new(not(*right))),
            sql_type: truth,
        },
        Expr::Or(left, right) => Bound {
            expr: Expr::And(Box::new(not(*left)), Box::new(not(*right))),
            sql_type: truth,
        },
        Expr::Not(operand) => *operand,
        expr => not(Bound {
            expr,
            sql_type: inner.sql_type,
        }),
    }
}

/// `condition`, already `simplified`, canonicalized as PostgreSQL 17's `find_duplicate_ors` canonicalizes a qualification, where NULL counts as false: from the inside out, an `OR` operand that is a NULL or false constant dropped and a true one making the `OR` true, an `AND` operand that is true dropped and a NULL or false one making the `AND` false, and each `OR` rewritten by `common_clauses`.
fn qualified(condition: Bound) -> Bound {
    let truth: SqlType = condition.sql_type;
    let junction: Junction = match &condition.expr {
        Expr::And(..) => Junction::And,
        Expr::Or(..) => Junction::Or,
        _ => return condition,
    };
    let mut kept: Vec<Bound> = Vec::new();
    for operand in operands(condition, junction) {
        let operand: Bound = qualified(operand);
        match (&operand.expr, junction) {
            (Expr::Constant(Value::Bool(true)), Junction::Or)
            | (Expr::Constant(Value::Bool(false) | Value::Null), Junction::And) => return operand,
            (Expr::Constant(Value::Bool(_) | Value::Null), _) => {}
            _ => kept.extend(operands(operand, junction)),
        }
    }
    match junction {
        Junction::Or => common_clauses(kept, truth),
        Junction::And => match kept.len() {
            0 => truth_constant(Some(true), truth),
            _ => joined(kept, junction, truth),
        },
    }
}

/// The `OR` of `arms` as PostgreSQL 17's `process_duplicate_ors` rewrites it: the clauses every arm's `AND` holds, taken in the order of the first shortest arm, `AND`ed with the `OR` of what each arm holds besides them, which an arm holding nothing else makes true and so drops. `(a AND b) OR (a AND c)` gives `a AND (b OR c)`, and `(a AND b) OR a` gives `a`.
fn common_clauses(arms: Vec<Bound>, truth: SqlType) -> Bound {
    if arms.len() <= 1 {
        return arms
            .into_iter()
            .next()
            .unwrap_or_else(|| truth_constant(Some(false), truth));
    }
    let clauses: Vec<Vec<Bound>> = arms
        .iter()
        .map(|arm| operands(arm.clone(), Junction::And))
        .collect();
    let shortest: usize = clauses.iter().map(Vec::len).min().unwrap_or(0);
    let mut reference: Vec<Bound> = Vec::new();
    for clause in clauses
        .iter()
        .find(|each| each.len() == shortest)
        .into_iter()
        .flatten()
    {
        if !reference.contains(clause) {
            reference.push(clause.clone());
        }
    }
    let mut winners: Vec<Bound> = reference
        .into_iter()
        .filter(|clause| in_every(&clauses, clause))
        .collect();
    if winners.is_empty() {
        return joined(arms, Junction::Or, truth);
    }
    let rests: Vec<Vec<Bound>> = clauses
        .into_iter()
        .map(|each| without(each, &winners))
        .collect();
    if rests.iter().all(|rest: &Vec<Bound>| !rest.is_empty()) {
        let arms: Vec<Bound> = rests
            .into_iter()
            .flat_map(|rest| operands(joined(rest, Junction::And, truth), Junction::Or))
            .collect();
        winners.push(joined(arms, Junction::Or, truth));
    }
    joined(
        winners
            .into_iter()
            .flat_map(|winner| operands(winner, Junction::And))
            .collect(),
        Junction::And,
        truth,
    )
}

/// Whether each of `clauses`, one `AND` list per `OR` arm, holds `clause`.
fn in_every(clauses: &[Vec<Bound>], clause: &Bound) -> bool {
    clauses.iter().all(|each| each.contains(clause))
}

/// `clauses` without those `winners` holds.
fn without(clauses: Vec<Bound>, winners: &[Bound]) -> Vec<Bound> {
    clauses
        .into_iter()
        .filter(|clause| !winners.contains(clause))
        .collect()
}

/// A name of a `WITH RECURSIVE` standing for the common table expression bound later under it, at `reach`: a reference to it before then is `Unsupported`.
fn later_cte(name: String, (definition, reach): (&Expression, usize)) -> NamedQuery {
    NamedQuery {
        name,
        query: BoundQuery {
            names: Vec::new(),
            types: Vec::new(),
            plan: Plan::OneRow,
            folds: QueryFolds::default(),
            prunable: Vec::new(),
            trimmed: false,
        },
        definition: definition.clone(),
        columns: Vec::new(),
        reach,
        references: 0,
        inline: false,
        materialized: None,
        role: CteRole::Later,
    }
}

/// Whether `cte` is a recursive query read more than once that calls a volatile function: PostgreSQL computes it once for every reference, but the engine computes it for each, so their rows could differ.
fn recomputed_apart(cte: &NamedQuery) -> bool {
    cte.role == CteRole::Recursive
        && cte.references > 1
        && cte
            .query
            .plan
            .expressions()
            .into_iter()
            .any(Bound::volatile)
}

/// How many times `plan` reads the work table numbered `work_table`, and how many of those reads pass through no set operation, outer join or other recursive query, which would read it otherwise than once per step. Refused with 42P19 when an aggregate call reads it, as PostgreSQL refuses one in a recursive term.
fn work_table_reads(plan: &Plan, work_table: usize) -> Result<(usize, usize), Unbound> {
    match plan {
        Plan::WorkTable(read, _) if *read == work_table => Ok((1, 1)),
        Plan::Aggregate(.., aggregates) if !aggregates.is_empty() => {
            match summed_reads(plan, work_table)? {
                (0, _) => Ok((0, 0)),
                _ => Err(Unbound::Refused(EngineError::new(
                    INVALID_RECURSION,
                    "aggregate functions are not allowed in a recursive query's recursive term",
                ))),
            }
        }
        Plan::SetOperation(..) | Plan::OuterJoin(..) | Plan::RecursiveUnion(_) => {
            Ok((summed_reads(plan, work_table)?.0, 0))
        }
        _ => summed_reads(plan, work_table),
    }
}

/// `work_table_reads` summed over the plans `plan` reads rows from.
fn summed_reads(plan: &Plan, work_table: usize) -> Result<(usize, usize), Unbound> {
    let mut reads: (usize, usize) = (0, 0);
    for input in plan.parts().1 {
        let (all, plain): (usize, usize) = work_table_reads(input, work_table)?;
        reads = (reads.0 + all, reads.1 + plain);
    }
    Ok(reads)
}
