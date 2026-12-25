//! `session_statement`: what a statement that sets up a client's session does, as SQLBabel's PostgreSQL parser reads it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Literal;
use sqlbabel_syntax::expressions::statements::models::UtilityStatement;

use crate::execute::models::{SessionStatement, SettingWord, Statement};

/// What `statement` does to the client's session when it is a transaction statement, a savepoint, a `SET`, a `RESET` of one setting or a `SHOW`; none for any other statement, and for a form whose effect is not read here, such as `COMMIT AND CHAIN`, `RESET ALL` or a `SET` to an expression.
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
        _ => None,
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
