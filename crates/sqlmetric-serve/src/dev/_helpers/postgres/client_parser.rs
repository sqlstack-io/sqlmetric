//! `ClientParser`: a client's SQL read as PostgreSQL reads it, in the forms DataFusion plans: `ABORT` as `ROLLBACK`, each statement rewritten (`sql_rewrites`), its reg casts answered (`reg_casts`), its functions in `FROM` planned (`from_functions`), a statement reading as LATERAL catalog rows dev never holds answered with none (`empty_catalogs`), its functions in `FROM` planned again, and each unnamed column calling `current_setting` named as PostgreSQL names it (`settings`). Its subqueries are planned as written, so DataFusion answers each as PostgreSQL does, `PlannableSubqueries` decorrelating those it otherwise would not, or the statement guard refuses it. Adapted from datafusion-pg-catalog 0.19's `PostgresCompatibilityParser`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use datafusion::arrow::datatypes::DataType;
use datafusion::common::{Result, ScalarValue};
use datafusion::execution::context::SessionState;
use datafusion::logical_expr::LogicalPlan;
use datafusion::prelude::SessionContext;
use datafusion::sql::parser::Statement as PlannedStatement;
use datafusion::sql::sqlparser::ast::Statement;
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::keywords::Keyword;
use datafusion::sql::sqlparser::parser::{Parser, ParserError};
use datafusion::sql::sqlparser::tokenizer::{Token, TokenWithSpan};

use crate::dev::_helpers::postgres::empty_catalogs::with_empty_outer;
use crate::dev::_helpers::postgres::from_functions::with_from_functions;
use crate::dev::_helpers::postgres::reg_casts::with_reg_casts;
use crate::dev::_helpers::postgres::settings::with_setting_columns_named;
use crate::dev::_helpers::postgres::sql_rewrites::rewritten;

/// Reads clients' SQL, knowing `table_functions`, those DataFusion answers as tables, and checking with `context` whether DataFusion plans a statement.
pub(crate) struct ClientParser {
    context: Arc<SessionContext>,
    table_functions: HashSet<String>,
}

impl ClientParser {
    /// A parser planning with `context`.
    pub(crate) fn new(context: Arc<SessionContext>) -> Self {
        let table_functions: HashSet<String> =
            context.state().table_functions().keys().cloned().collect();
        Self {
            context,
            table_functions,
        }
    }

    /// The statements of `sql`, each in the form DataFusion plans.
    pub(crate) async fn parse(&self, sql: &str) -> Result<Vec<Statement>, ParserError> {
        let mut statements: Vec<Statement> = Vec::new();
        let parsed: Vec<Statement> = Parser::new(&PostgreSqlDialect {})
            .with_tokens_with_locations(tokens(sql)?)
            .parse_statements()?;
        for statement in parsed {
            let statement: Statement = with_setting_columns_named(with_from_functions(
                rewritten(with_reg_casts(statement)),
                &self.table_functions,
            ));
            let emptied: Option<Statement> = with_empty_outer(&statement, &self.context)
                .await
                .map(|emptied: Statement| with_from_functions(emptied, &self.table_functions));
            statements.push(match emptied {
                Some(emptied)
                    if !self.plans(statement.clone()).await
                        && self.plans(emptied.clone()).await =>
                {
                    emptied
                }
                _ => statement,
            });
        }
        Ok(statements)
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

/// The tokens of `sql` as PostgreSQL's dialect reads them, each `ABORT` read as `ROLLBACK`, its synonym, which sqlparser does not read.
fn tokens(sql: &str) -> Result<Vec<TokenWithSpan>, ParserError> {
    Ok(Parser::new(&PostgreSqlDialect {})
        .try_with_sql(sql)?
        .into_tokens()
        .into_iter()
        .map(|token: TokenWithSpan| match &token.token {
            Token::Word(word) if word.keyword == Keyword::ABORT => TokenWithSpan {
                token: Token::make_keyword("ROLLBACK"),
                span: token.span,
            },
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
