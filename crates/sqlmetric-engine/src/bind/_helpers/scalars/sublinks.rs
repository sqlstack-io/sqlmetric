//! Subqueries in expressions bound as PostgreSQL 17 binds and plans them: a scalar subquery, `EXISTS`, and `IN` or `= ANY` over a subquery. One reading no column of the query around it is computed once, when first needed, as PostgreSQL computes an initplan; one reading columns of the query just around it is computed again for each of its rows, as PostgreSQL runs a correlated SubPlan. Reading a column two queries out, an aggregate over the query around it, or a `WITH` in a correlated subquery is `Unsupported`.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Literal;
use sqlbabel_syntax::expressions::queries::models::Select;

use crate::bind::_helpers::relations::queries::column;
use crate::bind::_helpers::scalars::costs::fallible;
use crate::bind::_helpers::scalars::expressions::{bound, plain};
use crate::bind::models::{
    Aggregate, AggregateContext, Binder, Bound, BoundQuery, Expr, OuterScope, Plan, Sublink,
    SublinkKind, Unbound,
};
use crate::constants::{GROUP_BY_CLAUSE, SYNTAX_ERROR};
use crate::errors::EngineError;
use crate::values::models::{PgType, SqlType};

/// The query a subquery in an expression holds, without the parentheses around it; one with clauses written outside its parentheses is `Unsupported`.
fn inner_query(expression: &Expression) -> Result<&Expression, Unbound> {
    match expression {
        Expression::Paren(paren) => inner_query(&paren.this),
        Expression::Subquery(subquery)
            if subquery.alias.is_none()
                && subquery.column_aliases.is_empty()
                && subquery.order_by.is_none()
                && subquery.limit.is_none()
                && subquery.offset.is_none()
                && subquery.distribute_by.is_none()
                && subquery.sort_by.is_none()
                && subquery.cluster_by.is_none()
                && !subquery.lateral =>
        {
            inner_query(&subquery.this)
        }
        Expression::Subquery(_) => Err(Unbound::Unsupported),
        other => Ok(other),
    }
}

/// `select` as PostgreSQL's `simplify_EXISTS_query` reads it under `EXISTS`, which asks only whether it has a row: its output columns, `DISTINCT` and `ORDER BY` dropped, so none is computed; a `LIMIT` of a positive integer constant dropped too, which cannot stop it before its first row; none when it is not a plain `SELECT` without `GROUP BY`, `HAVING`, `OFFSET` or another row limit, which PostgreSQL leaves whole.
fn simplified_exists(select: &Select) -> Option<Select> {
    let plain: bool = select.group_by.is_none()
        && select.having.is_none()
        && select.offset.is_none()
        && select
            .limit
            .as_ref()
            .is_none_or(|limit| !limit.percent && positive_count(&limit.this))
        && select.fetch.is_none()
        && select.windows.is_none()
        && select.qualify.is_none();
    if !plain {
        return None;
    }
    let mut simplified: Select = select.clone();
    simplified.expressions = vec![Expression::Literal(Box::new(Literal::Number(
        "1".to_owned(),
    )))];
    simplified.order_by = None;
    simplified.limit = None;
    simplified.distinct = false;
    simplified.distinct_on = None;
    Some(simplified)
}

/// Whether `expression`, a `LIMIT` count, is an integer constant above zero.
fn positive_count(expression: &Expression) -> bool {
    matches!(expression, Expression::Literal(literal)
        if matches!(literal.as_ref(), Literal::Number(digits) if digits.parse::<i64>().is_ok_and(|count| count > 0)))
}

/// Whether `plan` groups rows or expands them by set-returning function calls, which keeps PostgreSQL from simplifying the query under `EXISTS`.
fn groups_rows(plan: &Plan) -> bool {
    match plan {
        Plan::Aggregate(..) | Plan::Window(..) | Plan::SetExpand(_) => true,
        Plan::Project(input, _)
        | Plan::Filter(input, _)
        | Plan::Gate(input, _)
        | Plan::Sort(input, _)
        | Plan::Unique(input, _)
        | Plan::Limit(input, ..) => groups_rows(input),
        _ => false,
    }
}

/// Whether `plan`, a subquery's, calls an aggregate whose arguments, `FILTER` and `ORDER BY` read columns of the query around it and none of its own, which PostgreSQL computes in that query rather than this one.
fn aggregates_outer(plan: &Plan) -> bool {
    let outer_only = |aggregate: &Aggregate| {
        let reads: Vec<&Bound> = aggregate
            .args
            .iter()
            .chain(&aggregate.filter)
            .chain(&aggregate.order_exprs)
            .flat_map(Bound::descendants)
            .collect();
        reads.iter().any(|read| matches!(read.expr, Expr::Outer(_)))
            && !reads
                .iter()
                .any(|read| matches!(read.expr, Expr::Column(_)))
    };
    match plan {
        Plan::Aggregate(.., aggregates) if aggregates.iter().any(outer_only) => true,
        _ => plan.parts().1.into_iter().any(aggregates_outer),
    }
}

/// Whether `expression`, a subquery's query, has a `WITH` clause.
fn has_with(expression: &Expression) -> bool {
    matches!(expression, Expression::Select(select) if select.with.is_some())
}

impl Binder<'_> {
    /// `expression`, a subquery's query, bound with the scope in reach as the query around it, the expressions over that scope it reads, and whether it reads a column of that scope as written, a constant the binder writes in its place included.
    fn bind_correlated(
        &mut self,
        expression: &Expression,
    ) -> Result<(BoundQuery, Vec<Bound>, bool), Unbound> {
        let (level, read): (usize, usize) = (self.outer.len(), self.read_levels.len());
        self.outer.push(OuterScope {
            columns: self.scope.clone(),
            var_constants: self.var_constants.clone(),
            reads: Vec::new(),
        });
        let query: Result<BoundQuery, Unbound> = self.bind_query(expression, true);
        let args: Vec<Bound> = self
            .outer
            .pop()
            .map(|outer| outer.reads)
            .unwrap_or_default();
        let query: BoundQuery = query?;
        if !args.is_empty() && (has_with(expression) || aggregates_outer(&query.plan)) {
            return Err(Unbound::Unsupported);
        }
        let reads_row: bool = self.read_levels[read..].contains(&level);
        Ok((query, args, reads_row))
    }

    /// A scalar subquery: its one column's value in its one row, of that column's type; more columns are refused with 42601. In a `GROUP BY` item, one written as an output column of the same `SELECT` wrote one is that output column's subquery, so the two match as PostgreSQL matches them; an output column's subquery computing nothing volatile is kept for that.
    pub(crate) fn bind_scalar_sublink(
        &mut self,
        expression: &Expression,
    ) -> Result<Bound, Unbound> {
        let grouping: bool = self.aggregates == AggregateContext::Refused(GROUP_BY_CLAUSE);
        let written = self
            .written_sublinks
            .iter()
            .find(|(written, _)| grouping && written == expression);
        if let Some((_, bound)) = written {
            return Ok(bound.clone());
        }
        let (query, args, reads_row): (BoundQuery, Vec<Bound>, bool) =
            self.bind_correlated(inner_query(expression)?)?;
        let [sql_type]: [SqlType; 1] = query.types.clone().try_into().map_err(|_| {
            Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "subquery must return only one column",
            ))
        })?;
        let volatile: bool = computes_volatile(&query.plan);
        let bound: Bound = self.sublink(
            SublinkKind::Scalar,
            (query, args, reads_row),
            (None, None),
            sql_type,
        )?;
        if self.aggregates == AggregateContext::Allowed && !volatile && !bound.volatile() {
            self.written_sublinks
                .push((expression.clone(), bound.clone()));
        }
        Ok(bound)
    }

    /// `ARRAY(subquery)`: its rows' one column as an array of the column's type, an untyped column read as `text`, or of the column's arrays stacked when it is an array; refused with 42601 for another number of columns, as PostgreSQL refuses it; `Unsupported` for a type the engine has no array of.
    pub(crate) fn bind_array_sublink(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let [expression] = args else {
            return Err(Unbound::Unsupported);
        };
        let (query, args, reads_row): (BoundQuery, Vec<Bound>, bool) =
            self.bind_correlated(inner_query(expression)?)?;
        let [sql_type]: [SqlType; 1] = query.types.clone().try_into().map_err(|_| {
            Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "subquery must return only one column",
            ))
        })?;
        let array_type: PgType = match sql_type.pg_type {
            PgType::Array(_) => sql_type.pg_type,
            PgType::Unknown => PgType::Text.array_type().ok_or(Unbound::Unsupported)?,
            element => element.array_type().ok_or(Unbound::Unsupported)?,
        };
        self.sublink(
            SublinkKind::Array,
            (query, args, reads_row),
            (None, None),
            SqlType {
                domain: sql_type.domain,
                ..plain(array_type)
            },
        )
    }

    /// `EXISTS`, or `NOT EXISTS` when `negated`: whether the subquery has a row, its query bound as written, so its output columns are checked as PostgreSQL's parse analysis checks them, then simplified as PostgreSQL's planner simplifies it, the `LIMIT` it drops no longer counted as one limiting the statement's rows. It reads the row around it (`Sublink::reads_row`) only as PostgreSQL 17's `convert_EXISTS_sublink_to_join` pulls it up into a semi-join: once simplified, and through its `WHERE` alone, not its `FROM`; so one with `GROUP BY` or `HAVING`, or reading the row in a join's `ON`, stays a subplan.
    pub(crate) fn bind_exists(
        &mut self,
        expression: &Expression,
        negated: bool,
    ) -> Result<Bound, Unbound> {
        let expression: &Expression = inner_query(expression)?;
        let counted: Vec<usize> = self.ctes.iter().map(|cte| cte.references).collect();
        let limits_rows: bool = self.limits_rows;
        let mut query: (BoundQuery, Vec<Bound>, bool) = self.bind_correlated(expression)?;
        query.2 = false;
        if let (Expression::Select(select), false) = (expression, groups_rows(&query.0.plan))
            && let Some(simplified) = simplified_exists(select)
        {
            self.unbound_since(&counted, limits_rows);
            let from_only: Select = Select {
                where_clause: None,
                ..simplified.clone()
            };
            let (_, _, from_reads_row) =
                self.bind_correlated(&Expression::Select(Box::new(from_only)))?;
            self.unbound_since(&counted, limits_rows);
            query = self.bind_correlated(&Expression::Select(Box::new(simplified)))?;
            query.2 &= !from_reads_row;
        }
        let exists: Bound = self.sublink(
            SublinkKind::Exists,
            query,
            (None, None),
            plain(PgType::Bool),
        )?;
        Ok(match negated {
            true => bound(Expr::Not(Box::new(exists)), PgType::Bool),
            false => exists,
        })
    }

    /// The binding state an `EXISTS` subquery bound once more starts from: each common table expression's reference count as `counted` recorded, and `limits_rows` as it was.
    fn unbound_since(&mut self, counted: &[usize], limits_rows: bool) {
        for (cte, references) in self.ctes.iter_mut().zip(counted) {
            cte.references = *references;
        }
        self.limits_rows = limits_rows;
    }

    /// `left IN (subquery)`, `left = ANY (subquery)`, or `NOT IN` when `negated`: whether `=`, resolved over `left` and the subquery's one column as PostgreSQL resolves it, holds for some row; NULL when it holds for none and is NULL for some. A subquery of more columns is refused with 42601. One reading no column of the query around it whose rows can fail (`rows_can_fail`) is refused, since PostgreSQL's choice between hashing its rows and scanning them until one matches decides which of its rows it computes; a correlated one PostgreSQL always scans, and so does the engine.
    pub(crate) fn bind_any_sublink(
        &mut self,
        left: &Expression,
        expression: &Expression,
        negated: bool,
    ) -> Result<Bound, Unbound> {
        let read: usize = self.read_levels.len();
        let left: Bound = self.bind_expression(left)?;
        let reads_row: bool = self.read_levels[read..].contains(&self.outer.len());
        let (query, args, _): (BoundQuery, Vec<Bound>, bool) =
            self.bind_correlated(inner_query(expression)?)?;
        let [column_type]: [SqlType; 1] = query.types.clone().try_into().map_err(|_| {
            Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "subquery has too many columns",
            ))
        })?;
        let left: Bound = match (&left.expr, left.sql_type.pg_type) {
            (Expr::Parameter(_), PgType::Unknown) => return Err(Unbound::Unsupported),
            (_, PgType::Unknown) => self.coerced(left, plain(column_type.pg_type))?,
            _ => left,
        };
        let test: Bound = self.call(
            "=",
            vec![column(0, left.sql_type), column(1, column_type)],
            true,
        )?;
        if args.is_empty() && rows_can_fail(&query.plan) {
            return Err(Unbound::Unsupported);
        }
        let any: Bound = self.sublink(
            SublinkKind::Any,
            (query, args, reads_row),
            (Some(left), Some(test)),
            plain(PgType::Bool),
        )?;
        Ok(match negated {
            true => bound(Expr::Not(Box::new(any)), PgType::Bool),
            false => any,
        })
    }

    /// A subquery of `kind` over `query`, reading `args` of the query around it and its row as written when `reads_row`, kept in the next slot.
    fn sublink(
        &mut self,
        kind: SublinkKind,
        (query, args, reads_row): (BoundQuery, Vec<Bound>, bool),
        (left, test): (Option<Bound>, Option<Bound>),
        sql_type: SqlType,
    ) -> Result<Bound, Unbound> {
        let slot: usize = self.sublinks;
        self.sublinks += 1;
        Ok(Bound {
            expr: Expr::Sublink(Box::new(Sublink {
                kind,
                query,
                slot,
                left,
                test,
                args,
                reads_row,
                kept: false,
            })),
            sql_type,
        })
    }
}

/// Whether `plan` computes anything volatile in any step.
fn computes_volatile(plan: &Plan) -> bool {
    let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    own.into_iter().any(Bound::volatile) || inputs.into_iter().any(computes_volatile)
}

/// Whether computing a row of `plan` can fail: an expression of any step can, a function in `FROM` included, since whether PostgreSQL ever calls it depends on its plan, as when a semi-join's outer rows are all filtered out first.
fn rows_can_fail(plan: &Plan) -> bool {
    let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = plan.parts();
    own.into_iter().flat_map(Bound::descendants).any(fallible)
        || inputs.into_iter().any(rows_can_fail)
}
