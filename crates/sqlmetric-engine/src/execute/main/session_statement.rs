//! `session_statement`: what a statement that sets up a client's session does, as SQLBabel's PostgreSQL parser reads it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::{Identifier, Literal};
use sqlbabel_syntax::expressions::statements::models::UtilityStatement;

use crate::execute::models::{FetchRows, SessionStatement, SettingWord, Statement};

/// What `statement` does to the client's session when it is a transaction statement, a savepoint, a `SET`, a `RESET` of one setting, a `SHOW` or a cursor statement; none for any other statement, and for a form whose effect is not read here, such as `COMMIT AND CHAIN`, `RESET ALL` or a `SET` to an expression.
pub fn session_statement(statement: &Statement) -> Option<SessionStatement> {
    let Expression::UtilityStatement(utility) = &statement.tree else {
        return None;
    };
    let UtilityStatement {
        kind,
        options,
        operands,
        ..
    } = utility.as_ref();
    match kind.as_str() {
        "BEGIN" | "START TRANSACTION" => Some(SessionStatement::Begin),
        "COMMIT" if options.is_empty() => Some(SessionStatement::Commit),
        "ROLLBACK" if options.is_empty() => Some(SessionStatement::Rollback),
        "SAVEPOINT" => Some(SessionStatement::Savepoint),
        "RELEASE" => Some(SessionStatement::Release),
        "ROLLBACK TO" => Some(SessionStatement::RollbackTo),
        "SHOW" => match operands.as_slice() {
            [Expression::Identifier(name)] => Some(SessionStatement::Show {
                name: name.name.to_lowercase(),
            }),
            _ => None,
        },
        "SET" if !options.is_empty() => Some(SessionStatement::SetTransaction),
        "SET" => setting(operands),
        "DECLARE CURSOR" => declared(options, operands, &statement.text),
        "FETCH" => match operands.as_slice() {
            [
                Expression::Var(direction),
                count,
                Expression::Identifier(name),
            ] => Some(SessionStatement::Fetch {
                name: cursor_name(name),
                rows: fetched(&direction.this, count)?,
            }),
            _ => None,
        },
        "CLOSE" => match operands.as_slice() {
            [Expression::Identifier(name)] => Some(SessionStatement::Close {
                name: Some(cursor_name(name)),
            }),
            [Expression::Var(all)] if all.this == "ALL" => {
                Some(SessionStatement::Close { name: None })
            }
            _ => None,
        },
        _ => None,
    }
}

/// A cursor's name as PostgreSQL keeps it: in lower case unless it was quoted.
fn cursor_name(name: &Identifier) -> String {
    if name.quoted {
        name.name.clone()
    } else {
        name.name.to_lowercase()
    }
}

/// The `DECLARE` of `operands`, with `options`, as SQLBabel reads them, in the statement `text`; none for a `BINARY` cursor or a form not read here.
fn declared(
    options: &[Expression],
    operands: &[Expression],
    text: &str,
) -> Option<SessionStatement> {
    let binary: bool = options.iter().any(|option: &Expression| {
        matches!(option, Expression::Tuple(tuple)
            if matches!(tuple.expressions.as_slice(), [Expression::Var(word)] if word.this == "BINARY"))
    });
    match operands {
        [Expression::Identifier(name), query] if !binary => Some(SessionStatement::Declare {
            name: cursor_name(name),
            query: Box::new(Statement {
                tree: query.clone(),
                text: text.to_owned(),
            }),
        }),
        _ => None,
    }
}

/// The rows a `FETCH` in `direction`, of `count`, asks for, as SQLBabel reads them.
fn fetched(direction: &str, count: &Expression) -> Option<FetchRows> {
    match (direction, count) {
        ("FORWARD", Expression::Var(all)) if all.this == "ALL" => Some(FetchRows::All),
        ("FORWARD", Expression::Literal(literal)) => match literal.as_ref() {
            Literal::Number(number) => number.parse::<i64>().ok().map(FetchRows::Forward),
            _ => None,
        },
        ("FORWARD", _) => None,
        _ => Some(FetchRows::Moving),
    }
}

/// What a `SET` or `RESET` of `operands`, as SQLBabel reads them, does.
fn setting(operands: &[Expression]) -> Option<SessionStatement> {
    let [Expression::Tuple(tuple)] = operands else {
        return None;
    };
    let [Expression::Var(form), rest @ ..] = tuple.expressions.as_slice() else {
        return None;
    };
    let named = || match rest.first() {
        Some(Expression::Identifier(name)) => Some(name.name.to_lowercase()),
        _ => None,
    };
    match form.this.as_str() {
        "SET TRANSACTION" | "SET SESSION CHARACTERISTICS" => Some(SessionStatement::SetTransaction),
        "SET DEFAULT" if rest.len() == 1 => Some(SessionStatement::Set {
            name: named()?,
            value: None,
        }),
        "RESET" if rest.len() == 1 => Some(SessionStatement::Reset { name: named()? }),
        "SET" if rest.len() > 1 => Some(SessionStatement::Set {
            name: named()?,
            value: Some(rest.iter().skip(1).map(word).collect::<Option<_>>()?),
        }),
        _ => None,
    }
}

/// `value`, one item of a `SET`'s list, when it is a string, a number or a boolean.
fn word(value: &Expression) -> Option<SettingWord> {
    match value {
        Expression::Literal(literal) => match literal.as_ref() {
            Literal::String(text) => Some(SettingWord::Text(text.clone())),
            Literal::Number(number) => Some(SettingWord::Number(number.clone())),
            _ => None,
        },
        Expression::Boolean(flag) => Some(SettingWord::Text(flag.value.to_string())),
        _ => None,
    }
}
