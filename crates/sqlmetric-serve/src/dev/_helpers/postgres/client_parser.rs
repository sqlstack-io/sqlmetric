//! `ClientParser`: a client's SQL read as PostgreSQL reads it, in the forms DataFusion plans: `ABORT` as `ROLLBACK`, a few catalog queries it cannot plan swapped for queries answering no rows (`SWAPPED_QUERIES`), each statement rewritten (`sql_rewrites`), and its reg casts answered (`reg_casts`). Its subqueries are planned as written, so DataFusion answers each as PostgreSQL does, `PlannableSubqueries` decorrelating those it otherwise would not, or the statement guard refuses it. Adapted from datafusion-pg-catalog 0.19's `PostgresCompatibilityParser`.

use datafusion::sql::sqlparser::ast::Statement;
use datafusion::sql::sqlparser::dialect::PostgreSqlDialect;
use datafusion::sql::sqlparser::keywords::Keyword;
use datafusion::sql::sqlparser::parser::{Parser, ParserError};
use datafusion::sql::sqlparser::tokenizer::{Span, Token, TokenWithSpan};

use crate::dev::_helpers::postgres::reg_casts::with_reg_casts;
use crate::dev::_helpers::postgres::sql_rewrites::rewritten;
use crate::dev::constants::SWAPPED_QUERIES;

/// Reads clients' SQL, answering the queries of `swaps` with those it swaps them for.
pub(crate) struct ClientParser {
    swaps: Vec<(Vec<Token>, Vec<Token>)>,
}

impl ClientParser {
    /// A parser swapping `SWAPPED_QUERIES`; an error when one does not tokenize.
    pub(crate) fn new() -> Result<Self, ParserError> {
        let swaps: Vec<(Vec<Token>, Vec<Token>)> = SWAPPED_QUERIES
            .iter()
            .map(|(client, answered)| Ok((statement_tokens(client)?, statement_tokens(answered)?)))
            .collect::<Result<_, ParserError>>()?;
        Ok(Self { swaps })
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
            statements.push(statement);
        }
        Ok(statements)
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
