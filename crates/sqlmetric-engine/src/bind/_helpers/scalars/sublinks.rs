//! Subqueries in expressions bound as PostgreSQL 17 binds and plans them: a scalar subquery, `EXISTS`, and `IN` or `= ANY` over a subquery, each reading no column of the query around it, so PostgreSQL computes it once, when first needed. A subquery reading a column of the query around it is `Unsupported`, since binding it sees no outer column.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Literal;
use sqlbabel_syntax::expressions::queries::models::Select;

use crate::bind::_helpers::relations::queries::column;
use crate::bind::_helpers::scalars::costs::{fallible, folds_can_fail};
use crate::bind::_helpers::scalars::expressions::{bound, plain};
use crate::bind::models::{Binder, Bound, BoundQuery, Expr, Plan, Sublink, SublinkKind, Unbound};
use crate::constants::SYNTAX_ERROR;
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

/// `select` as PostgreSQL's `simplify_EXISTS_query` reads it under `EXISTS`, which asks only whether it has a row: its output columns, `DISTINCT` and `ORDER BY` dropped, so none is computed; none when it is not a plain `SELECT` without `GROUP BY`, `HAVING`, `OFFSET` or a row limit, which PostgreSQL leaves whole.
fn simplified_exists(select: &Select) -> Option<Select> {
    let plain: bool = select.group_by.is_none()
        && select.having.is_none()
        && select.offset.is_none()
        && select.limit.is_none()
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
    simplified.distinct = false;
    simplified.distinct_on = None;
    Some(simplified)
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

impl Binder<'_> {
    /// A scalar subquery: its one column's value in its one row, of that column's type; more columns are refused with 42601.
    pub(crate) fn bind_scalar_sublink(
        &mut self,
        expression: &Expression,
    ) -> Result<Bound, Unbound> {
        let query: BoundQuery = self.bind_query(inner_query(expression)?, true)?;
        let [sql_type]: [SqlType; 1] = query.types.clone().try_into().map_err(|_| {
            Unbound::Refused(EngineError::new(
                SYNTAX_ERROR,
                "subquery must return only one column",
            ))
        })?;
        self.sublink(SublinkKind::Scalar, query, (None, None), sql_type)
    }

    /// `EXISTS`, or `NOT EXISTS` when `negated`: whether the subquery has a row, its query bound as written, so its output columns are checked as PostgreSQL's parse analysis checks them, then simplified as PostgreSQL's planner simplifies it.
    pub(crate) fn bind_exists(
        &mut self,
        expression: &Expression,
        negated: bool,
    ) -> Result<Bound, Unbound> {
        let expression: &Expression = inner_query(expression)?;
        let counted: Vec<usize> = self.ctes.iter().map(|cte| cte.references).collect();
        let mut query: BoundQuery = self.bind_query(expression, true)?;
        if let (Expression::Select(select), false) = (expression, groups_rows(&query.plan))
            && let Some(simplified) = simplified_exists(select)
        {
            for (cte, references) in self.ctes.iter_mut().zip(counted) {
                cte.references = references;
            }
            query = self.bind_query(&Expression::Select(Box::new(simplified)), true)?;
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

    /// `left IN (subquery)`, `left = ANY (subquery)`, or `NOT IN` when `negated`: whether `=`, resolved over `left` and the subquery's one column as PostgreSQL resolves it, holds for some row; NULL when it holds for none and is NULL for some. A subquery of more columns is refused with 42601. One that can fail falls back, since PostgreSQL's choice between hashing its rows and scanning them until one matches decides which of its rows it computes.
    pub(crate) fn bind_any_sublink(
        &mut self,
        left: &Expression,
        expression: &Expression,
        negated: bool,
    ) -> Result<Bound, Unbound> {
        let left: Bound = self.bind_expression(left)?;
        let query: BoundQuery = self.bind_query(inner_query(expression)?, true)?;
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
        if query.plan.expressions().into_iter().any(fallible) {
            return Err(Unbound::Unsupported);
        }
        let any: Bound = self.sublink(
            SublinkKind::Any,
            query,
            (Some(left), Some(test)),
            plain(PgType::Bool),
        )?;
        Ok(match negated {
            true => bound(Expr::Not(Box::new(any)), PgType::Bool),
            false => any,
        })
    }

    /// A subquery of `kind` over `query`, kept in the next slot; one whose planning folds an expression that can fail falls back, since PostgreSQL plans it only when the expression holding it survives its own folding.
    fn sublink(
        &mut self,
        kind: SublinkKind,
        query: BoundQuery,
        (left, test): (Option<Bound>, Option<Bound>),
        sql_type: SqlType,
    ) -> Result<Bound, Unbound> {
        if folds_can_fail(&query) {
            return Err(Unbound::Unsupported);
        }
        let slot: usize = self.sublinks;
        self.sublinks += 1;
        Ok(Bound {
            expr: Expr::Sublink(Box::new(Sublink {
                kind,
                query,
                slot,
                left,
                test,
            })),
            sql_type,
        })
    }
}
