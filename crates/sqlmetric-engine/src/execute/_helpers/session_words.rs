//! The parts of a session statement SQLBabel's PostgreSQL parser reads: a `SET`'s operands, a cursor's name, a `DECLARE` and a `FETCH`'s count.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::{Identifier, Literal};

use crate::constants::{
    ALL_WORD, BINARY_WORD, FORWARD_WORD, RELEASE_KIND, RESET_FORM, ROLLBACK_TO_KIND,
    SAVEPOINT_KIND, SET_DEFAULT_FORM, SET_KIND, SET_SESSION_CHARACTERISTICS_FORM,
    SET_TRANSACTION_FORM,
};
use crate::execute::models::{FetchRows, SessionStatement, SettingWord, Statement};

/// A cursor's or savepoint's name as PostgreSQL keeps it: in lower case unless it was quoted.
pub(crate) fn folded_name(name: &Identifier) -> String {
    if name.quoted {
        name.name.clone()
    } else {
        name.name.to_lowercase()
    }
}

/// The `DECLARE` of `operands`, with `options`, as SQLBabel reads them, in the statement `text`; none for a `BINARY` cursor or a form not read here.
pub(crate) fn declared(
    options: &[Expression],
    operands: &[Expression],
    text: &str,
) -> Option<SessionStatement> {
    let binary: bool = options.iter().any(|option: &Expression| {
        matches!(option, Expression::Tuple(tuple)
            if matches!(tuple.expressions.as_slice(), [Expression::Var(word)] if word.this == BINARY_WORD))
    });
    match operands {
        [Expression::Identifier(name), query] if !binary => Some(SessionStatement::Declare {
            name: folded_name(name),
            query: Box::new(Statement {
                tree: query.clone(),
                text: text.to_owned(),
            }),
        }),
        _ => None,
    }
}

/// The rows a `FETCH` in `direction`, of `count`, asks for, as SQLBabel reads them; none for a count outside 64 bits, which is refused.
pub(crate) fn fetched(direction: &str, count: &Expression) -> Option<FetchRows> {
    match (direction, count) {
        (FORWARD_WORD, Expression::Var(all)) if all.this == ALL_WORD => Some(FetchRows::All),
        (FORWARD_WORD, Expression::Literal(literal)) => match literal.as_ref() {
            Literal::Number(number) => match number.parse::<i64>() {
                Ok(count) => Some(FetchRows::Forward(count)),
                Err(_) => None,
            },
            _ => None,
        },
        (FORWARD_WORD, _) => None,
        _ => Some(FetchRows::Moving),
    }
}

/// The savepoint statement of `kind` over `operands`, the savepoint's name, as SQLBabel reads them.
pub(crate) fn savepoint(kind: &str, operands: &[Expression]) -> Option<SessionStatement> {
    let [Expression::Identifier(name)] = operands else {
        return None;
    };
    let name: String = folded_name(name);
    match kind {
        SAVEPOINT_KIND => Some(SessionStatement::Savepoint { name }),
        RELEASE_KIND => Some(SessionStatement::Release { name }),
        ROLLBACK_TO_KIND => Some(SessionStatement::RollbackTo { name }),
        _ => None,
    }
}

/// What a `SET` or `RESET` of `operands`, as SQLBabel reads them, does; `local` for `SET LOCAL`.
pub(crate) fn setting(operands: &[Expression], local: bool) -> Option<SessionStatement> {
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
        SET_TRANSACTION_FORM | SET_SESSION_CHARACTERISTICS_FORM => {
            Some(SessionStatement::SetTransaction)
        }
        SET_DEFAULT_FORM if rest.len() == 1 => Some(SessionStatement::Set {
            name: named()?,
            value: None,
            local,
        }),
        RESET_FORM if rest.len() == 1 => Some(SessionStatement::Reset { name: named()? }),
        SET_KIND if rest.len() > 1 => Some(SessionStatement::Set {
            name: named()?,
            value: Some(rest.iter().skip(1).map(word).collect::<Option<_>>()?),
            local,
        }),
        _ => None,
    }
}

/// `value`, one item of a `SET`'s list, when it is a string, a number or a boolean.
pub(crate) fn word(value: &Expression) -> Option<SettingWord> {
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
