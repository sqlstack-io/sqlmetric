//! `SubqueryKeeper`: a client's SQL with the subqueries of its select lists kept from datafusion-pg-catalog 0.19's `RemoveSubqueryFromProjection`, which replaces each one it deems correlated with NULL, as it deems any qualifier other than an aliased table's (<https://github.com/datafusion-contrib/datafusion-postgres/issues/178>). A kept subquery is parenthesised once more, a shape that rule skips, so DataFusion plans it and answers as PostgreSQL does, or refuses it; `tests/replay/postgres.toml` holds a query of each shape kept, so a release of the rule that nulls them again fails it. Remove this once the rule nulls no subquery DataFusion can plan.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::ControlFlow;
use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::{Result, ScalarValue};
use datafusion::execution::context::SessionState;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as PlannedStatement;
use datafusion::sql::sqlparser::ast::{
    Expr, Join, Query, SelectItem, SetExpr, Statement, TableFactor, TableWithJoins, Value,
    ValueWithSpan, Visit, VisitMut, Visitor, VisitorMut,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::parser::Parser;
use datafusion_postgres::datafusion_pg_catalog::sql::PostgresCompatibilityParser;

use crate::dev::constants::CATALOG_SCHEMAS;

/// Keeps subqueries from `RemoveSubqueryFromProjection`, checking with `parser`, datafusion-pg-catalog's, and `context` whether DataFusion plans a kept subquery that reads only the catalog.
pub(crate) struct SubqueryKeeper {
    pub(crate) parser: PostgresCompatibilityParser,
    pub(crate) context: Arc<SessionContext>,
}

impl SubqueryKeeper {
    /// `sql` with each subquery of a select list that `RemoveSubqueryFromProjection` would replace with NULL parenthesised, but for one that reads only catalog tables and that DataFusion cannot plan: drivers read the catalog with such subqueries, as psql's `\d` reads collations, and answered NULL, they still read it. `sql` itself when it keeps none, or does not parse, so datafusion-postgres reads every other query as the client wrote it.
    pub(crate) async fn kept<'a>(&self, sql: &'a str) -> Cow<'a, str> {
        let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) else {
            return Cow::Borrowed(sql);
        };
        let mut kept: Vec<Statement> = Vec::with_capacity(statements.len());
        let mut changed: bool = false;
        for statement in statements {
            let (statement, wrapped): (Statement, bool) = self.kept_statement(statement).await;
            changed |= wrapped;
            kept.push(statement);
        }
        if !changed {
            return Cow::Borrowed(sql);
        }
        Cow::Owned(
            kept.iter()
                .map(ToString::to_string)
                .collect::<Vec<String>>()
                .join("; "),
        )
    }

    /// `statement` with its subqueries kept, and whether it kept one.
    async fn kept_statement(&self, statement: Statement) -> (Statement, bool) {
        let mut catalog: Vec<bool> = Vec::new();
        wrapped(statement.clone(), |query: &Query| {
            catalog.push(reads_only_catalog(query));
            false
        });
        let mut keep: Vec<bool> = Vec::with_capacity(catalog.len());
        for (candidate, only_catalog) in catalog.iter().enumerate() {
            keep.push(!only_catalog || self.plans(only(statement.clone(), candidate)).await);
        }
        let mut next: usize = 0;
        wrapped(statement, |_: &Query| {
            let kept: bool = keep.get(next).copied().unwrap_or(false);
            next += 1;
            kept
        })
    }

    /// Whether DataFusion plans `statement`, read by datafusion-pg-catalog's parser, as it plans a prepared statement: optimized when parsed, then bound and planned to run, optimized again.
    async fn plans(&self, statement: Statement) -> bool {
        let Ok(parsed) = self.parser.parse(&statement.to_string()) else {
            return false;
        };
        let state: SessionState = self.context.state();
        for statement in parsed {
            let Ok(plan) = state
                .statement_to_plan(PlannedStatement::Statement(Box::new(statement)))
                .await
            else {
                return false;
            };
            let Ok(plan) = bound(plan) else {
                return false;
            };
            let Ok(optimized) = state.optimize(&plan) else {
                return false;
            };
            if state.create_physical_plan(&optimized).await.is_err() {
                return false;
            }
        }
        true
    }
}

/// `plan` with each parameter bound to a value of its type, as a prepared statement is bound before it runs; a parameter of no known type is bound to NULL.
fn bound(plan: LogicalPlan) -> Result<LogicalPlan> {
    let types: HashMap<String, Option<DataType>> = plan.get_parameter_types()?;
    if types.is_empty() {
        return Ok(plan);
    }
    let values: Vec<ScalarValue> = (1..=types.len())
        .map(|position: usize| match types.get(&format!("${position}")) {
            Some(Some(data_type)) => ScalarValue::new_default(data_type),
            _ => Ok(ScalarValue::Null),
        })
        .collect::<Result<Vec<ScalarValue>>>()?;
    plan.with_param_values(values)
}

/// `statement` with only its `candidate`th subquery, counting those `RemoveSubqueryFromProjection` would null, kept.
fn only(statement: Statement, candidate: usize) -> Statement {
    let mut next: usize = 0;
    wrapped(statement, |_: &Query| {
        let chosen: bool = next == candidate;
        next += 1;
        chosen
    })
    .0
}

/// `statement` with each subquery `RemoveSubqueryFromProjection` would null, in order, parenthesised when `keep` holds for it, and whether one was.
fn wrapped(mut statement: Statement, keep: impl FnMut(&Query) -> bool) -> (Statement, bool) {
    let mut keeper = KeptSubqueries { keep, kept: false };
    let _ = VisitMut::visit(&mut statement, &mut keeper);
    (statement, keeper.kept)
}

/// Offers each subquery `RemoveSubqueryFromProjection` would replace with NULL to `keep`, in order, and parenthesises it when `keep` holds; `kept` records whether it parenthesised one.
struct KeptSubqueries<F: FnMut(&Query) -> bool> {
    keep: F,
    kept: bool,
}

impl<F: FnMut(&Query) -> bool> VisitorMut for KeptSubqueries<F> {
    type Break = ();

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        let SetExpr::Select(select) = query.body.as_mut() else {
            return ControlFlow::Continue(());
        };
        for item in &mut select.projection {
            let (SelectItem::UnnamedExpr(expression)
            | SelectItem::ExprWithAlias {
                expr: expression, ..
            }) = item
            else {
                continue;
            };
            let Expr::Subquery(subquery) = expression else {
                continue;
            };
            if nulled(subquery) && (self.keep)(subquery) {
                let subquery: Expr = std::mem::replace(expression, Expr::Value(Value::Null.into()));
                *expression = Expr::Nested(Box::new(subquery));
                self.kept = true;
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether `RemoveSubqueryFromProjection` deems `query` correlated, and so replaces it with NULL: its body is a select that holds a parameter, or a qualified column whose qualifier is not the alias of a table it reads; it collects no other names, such as those of derived tables or unaliased tables.
fn nulled(query: &Query) -> bool {
    let SetExpr::Select(select) = query.body.as_ref() else {
        return false;
    };
    let aliases: HashSet<String> = select
        .from
        .iter()
        .flat_map(relations)
        .filter_map(|relation: &TableFactor| match relation {
            TableFactor::Table {
                alias: Some(alias), ..
            } => Some(alias.name.value.clone()),
            _ => None,
        })
        .collect();
    Visit::visit(query, &mut Correlation { aliases: &aliases }).is_break()
}

/// The tables `from` reads: its first and each it joins.
fn relations(from: &TableWithJoins) -> impl Iterator<Item = &TableFactor> {
    std::iter::once(&from.relation).chain(from.joins.iter().map(|join: &Join| &join.relation))
}

/// Whether `query` reads only tables, none derived, of `pg_catalog` or `information_schema`, named with their schema or, as datafusion-pg-catalog names them, with `pg_`.
fn reads_only_catalog(query: &Query) -> bool {
    Visit::visit(query, &mut CatalogTables).is_continue()
}

/// Stops at the first table outside the catalog, or one that is no table.
struct CatalogTables;

impl Visitor for CatalogTables {
    type Break = ();

    fn pre_visit_table_factor(&mut self, table: &TableFactor) -> ControlFlow<Self::Break> {
        let TableFactor::Table { name, .. } = table else {
            return ControlFlow::Break(());
        };
        let parts: Vec<&str> = name
            .0
            .iter()
            .filter_map(|part| part.as_ident())
            .map(|ident| ident.value.as_str())
            .collect();
        match parts.as_slice() {
            [schema, _] if CATALOG_SCHEMAS.contains(schema) => ControlFlow::Continue(()),
            [table] if table.starts_with("pg_") => ControlFlow::Continue(()),
            _ => ControlFlow::Break(()),
        }
    }
}

/// Stops at the first parameter, or qualified column whose qualifier `aliases` does not hold.
struct Correlation<'a> {
    aliases: &'a HashSet<String>,
}

impl Visitor for Correlation<'_> {
    type Break = ();

    fn pre_visit_expr(&mut self, expression: &Expr) -> ControlFlow<Self::Break> {
        match expression {
            Expr::Value(ValueWithSpan {
                value: Value::Placeholder(_),
                ..
            }) => ControlFlow::Break(()),
            Expr::CompoundIdentifier(parts)
                if parts
                    .first()
                    .is_some_and(|qualifier| !self.aliases.contains(&qualifier.value)) =>
            {
                ControlFlow::Break(())
            }
            _ => ControlFlow::Continue(()),
        }
    }
}
