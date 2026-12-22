//! `ClientParser`: a client's SQL read as PostgreSQL reads it, in the forms DataFusion plans: `ABORT` as `ROLLBACK`, a few catalog queries it cannot plan swapped for queries answering no rows (`SWAPPED_QUERIES`), each statement rewritten (`sql_rewrites`), its reg casts answered (`reg_casts`), and each subquery of a select list that reads only the catalog and that DataFusion cannot plan answered NULL, since drivers read the catalog with such subqueries, as psql's `\d` reads collations, and answered NULL, they still read it. Every other subquery is planned as written, so DataFusion answers it as PostgreSQL does, or refuses it. Adapted from datafusion-pg-catalog 0.19's `PostgresCompatibilityParser`.

use std::collections::HashMap;
use std::ops::ControlFlow;
use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::{Result, ScalarValue};
use datafusion::execution::context::SessionState;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as PlannedStatement;
use datafusion::sql::sqlparser::ast::{
    Expr, Query, SelectItem, SetExpr, Statement, TableFactor, Value, Visit, VisitMut, Visitor,
    VisitorMut,
};
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::keywords::Keyword;
use datafusion::sql::sqlparser::parser::{Parser, ParserError};
use datafusion::sql::sqlparser::tokenizer::{Span, Token, TokenWithSpan};

use crate::dev::_helpers::postgres::reg_casts::with_reg_casts;
use crate::dev::_helpers::postgres::sql_rewrites::rewritten;
use crate::dev::constants::{CATALOG_SCHEMAS, SWAPPED_QUERIES};

/// Reads clients' SQL, answering the queries of `swaps` with those it swaps them for and checking with `context` whether DataFusion plans a subquery that reads only the catalog.
pub(crate) struct ClientParser {
    context: Arc<SessionContext>,
    swaps: Vec<(Vec<Token>, Vec<Token>)>,
}

impl ClientParser {
    /// A parser planning with `context`, swapping `SWAPPED_QUERIES`; an error when one does not tokenize.
    pub(crate) fn new(context: Arc<SessionContext>) -> Result<Self, ParserError> {
        let swaps: Vec<(Vec<Token>, Vec<Token>)> = SWAPPED_QUERIES
            .iter()
            .map(|(client, answered)| Ok((statement_tokens(client)?, statement_tokens(answered)?)))
            .collect::<Result<_, ParserError>>()?;
        Ok(Self { context, swaps })
    }

    /// The statements of `sql`, each in the form DataFusion plans.
    pub(crate) async fn parse(&self, sql: &str) -> Result<Vec<Statement>, ParserError> {
        let mut statements: Vec<Statement> = Vec::new();
        let tokens: Vec<TokenWithSpan> = self
            .swapped(tokens(sql)?)
            .into_iter()
            .map(|token: Token| TokenWithSpan {
                token,
                span: Span::empty(),
            })
            .collect();
        let parsed: Vec<Statement> = Parser::new(&PostgreSqlDialect {})
            .with_tokens_with_locations(tokens)
            .parse_statements()?;
        for statement in parsed {
            let statement: Statement = rewritten(with_reg_casts(statement));
            statements.push(self.with_catalog_subqueries(statement).await);
        }
        Ok(statements)
    }

    /// `statement` with each subquery of a select list that reads only the catalog answered NULL when DataFusion cannot plan the statement with it, the others such answered NULL; when it cannot plan those it keeps together, as a subquery kept within another that reads a column the other's nulling hid, those kept are answered NULL too, one at a time from the last offered, the outermost, until it plans.
    async fn with_catalog_subqueries(&self, statement: Statement) -> Statement {
        let mut catalog: Vec<bool> = Vec::new();
        nulled(statement.clone(), |query: &Query| {
            catalog.push(reads_only_catalog(query));
            false
        });
        if !catalog.contains(&true) {
            return statement;
        }
        let mut null: Vec<bool> = Vec::with_capacity(catalog.len());
        for (candidate, only_catalog) in catalog.iter().enumerate() {
            let others: Statement = {
                let mut next: usize = 0;
                nulled(statement.clone(), |_: &Query| {
                    let other: bool =
                        next != candidate && catalog.get(next).copied().unwrap_or(false);
                    next += 1;
                    other
                })
            };
            null.push(*only_catalog && !self.plans(others).await);
        }
        let kept: Vec<usize> = catalog
            .iter()
            .zip(&null)
            .enumerate()
            .filter(|(_, (only_catalog, null))| **only_catalog && !**null)
            .map(|(candidate, _)| candidate)
            .collect();
        for nulling in std::iter::once(None).chain(kept.into_iter().rev().map(Some)) {
            if let Some(candidate) = nulling
                && let Some(nulled) = null.get_mut(candidate)
            {
                *nulled = true;
            }
            let answered: Statement = nulled_by(statement.clone(), &null);
            if null == catalog || self.plans(answered.clone()).await {
                return answered;
            }
        }
        nulled_by(statement, &catalog)
    }

    /// Whether DataFusion plans `statement` as it plans a prepared statement: planned, then bound and optimized, and planned to run.
    async fn plans(&self, statement: Statement) -> bool {
        let state: SessionState = self.context.state();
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
        let Ok(_) = state.create_physical_plan(&optimized).await else {
            return false;
        };
        true
    }
}

impl ClientParser {
    /// `tokens` with each run that matches a swapped query, skipping the semicolons between them, replaced by its swap.
    fn swapped(&self, tokens: Vec<Token>) -> Vec<Token> {
        let mut swapped: Vec<Token> = Vec::with_capacity(tokens.len());
        let mut start: usize = 0;
        while let Some(token) = tokens.get(start) {
            let swap: Option<(usize, &Vec<Token>)> = (!matches!(token, Token::SemiColon))
                .then(|| self.swap(&tokens[start..]))
                .flatten();
            match swap {
                Some((length, answered)) => {
                    swapped.extend(answered.iter().cloned());
                    start += length;
                }
                None => {
                    swapped.push(token.clone());
                    start += 1;
                }
            }
        }
        swapped
    }
}

impl ClientParser {
    /// The swap of the first swapped query `tokens` begin with, and how many of them it matches.
    fn swap(&self, tokens: &[Token]) -> Option<(usize, &Vec<Token>)> {
        for (client, answered) in &self.swaps {
            if let Some(length) = matched(tokens, client) {
                return Some((length, answered));
            }
        }
        None
    }
}

/// The tokens of `sql`, a statement, without its semicolons, as a swapped query is matched.
fn statement_tokens(sql: &str) -> Result<Vec<Token>, ParserError> {
    let mut tokens: Vec<Token> = tokens(sql)?;
    tokens.retain(|token: &Token| !matches!(token, Token::SemiColon));
    Ok(tokens)
}

/// How many of `tokens`, from the first, `pattern` matches, skipping semicolons, a placeholder of `pattern` matching any one token; none when it does not match them.
fn matched(tokens: &[Token], pattern: &[Token]) -> Option<usize> {
    let mut length: usize = 0;
    for expected in pattern {
        while matches!(tokens.get(length), Some(Token::SemiColon)) {
            length += 1;
        }
        let token: &Token = tokens.get(length)?;
        if !matches!(expected, Token::Placeholder(_)) && token != expected {
            return None;
        }
        length += 1;
    }
    (!pattern.is_empty()).then_some(length)
}

/// The tokens of `sql` as PostgreSQL's dialect reads them, without whitespace, each `ABORT` read as `ROLLBACK`, its synonym, which sqlparser does not read.
fn tokens(sql: &str) -> Result<Vec<Token>, ParserError> {
    Ok(Parser::new(&PostgreSqlDialect {})
        .try_with_sql(sql)?
        .into_tokens()
        .into_iter()
        .map(|token: TokenWithSpan| token.token)
        .filter(|token: &Token| !matches!(token, Token::Whitespace(_)))
        .map(|token: Token| match &token {
            Token::Word(word) if word.keyword == Keyword::ABORT => Token::make_keyword("ROLLBACK"),
            _ => token,
        })
        .collect())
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

/// `statement` with each subquery of a select list answered NULL where `null`, in the order `nulled` offers them, holds.
fn nulled_by(statement: Statement, null: &[bool]) -> Statement {
    let mut next: usize = 0;
    nulled(statement, |_: &Query| {
        let nulled: bool = null.get(next).copied().unwrap_or(false);
        next += 1;
        nulled
    })
}

/// `statement` with each subquery of a select list for which `null` holds answered NULL, offered to `null` in order, each after those it holds.
fn nulled(mut statement: Statement, null: impl FnMut(&Query) -> bool) -> Statement {
    let _ = VisitMut::visit(&mut statement, &mut Nulled { null });
    statement
}

/// Offers each subquery of a select list to `null`, after those it holds, and answers it NULL when `null` holds.
struct Nulled<F: FnMut(&Query) -> bool> {
    null: F,
}

impl<F: FnMut(&Query) -> bool> VisitorMut for Nulled<F> {
    type Break = ();

    fn post_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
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
            if let Expr::Subquery(subquery) = expression
                && (self.null)(subquery)
            {
                *expression = Expr::Value(Value::Null.into());
            }
        }
        ControlFlow::Continue(())
    }
}

/// Whether `query` reads only tables, none derived, of `pg_catalog` or `information_schema`, named with their schema or unqualified with `pg_`, which the search path finds in `pg_catalog`.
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
