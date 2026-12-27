//! `session_statement`: what a statement that sets up a client's session does, as SQLBabel's PostgreSQL parser reads it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::statements::models::UtilityStatement;

use crate::constants::{
    ALL_WORD, BEGIN_KIND, CLOSE_KIND, COMMIT_KIND, DEALLOCATE_KIND, DECLARE_CURSOR_KIND,
    DISCARD_KIND, FETCH_KIND, RELEASE_KIND, ROLLBACK_KIND, ROLLBACK_TO_KIND, SAVEPOINT_KIND,
    SET_KIND, SHOW_KIND, START_TRANSACTION_KIND,
};
use crate::execute::_helpers::session_words::{declared, fetched, folded_name, savepoint, setting};
use crate::execute::models::{SessionStatement, Statement};

/// What `statement` does to the client's session when it is a transaction statement, a savepoint, a `SET`, a `RESET` of one setting, a `SHOW`, a cursor statement, a `DEALLOCATE` or a `DISCARD`; none for any other statement, and for a form whose effect is not read here, such as `COMMIT AND CHAIN`, `RESET ALL` or a `SET` to an expression.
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
        BEGIN_KIND | START_TRANSACTION_KIND => Some(SessionStatement::Begin),
        COMMIT_KIND if options.is_empty() => Some(SessionStatement::Commit),
        ROLLBACK_KIND if options.is_empty() => Some(SessionStatement::Rollback),
        SAVEPOINT_KIND | RELEASE_KIND | ROLLBACK_TO_KIND => savepoint(kind, operands),
        SHOW_KIND => match operands.as_slice() {
            [Expression::Identifier(name)] => Some(SessionStatement::Show {
                name: name.name.to_lowercase(),
            }),
            _ => None,
        },
        SET_KIND => setting(operands, !options.is_empty()),
        DECLARE_CURSOR_KIND => declared(options, operands, &statement.text),
        FETCH_KIND => match operands.as_slice() {
            [
                Expression::Var(direction),
                count,
                Expression::Identifier(name),
            ] => Some(SessionStatement::Fetch {
                name: folded_name(name),
                rows: fetched(&direction.this, count)?,
            }),
            _ => None,
        },
        CLOSE_KIND => match operands.as_slice() {
            [Expression::Identifier(name)] => Some(SessionStatement::Close {
                name: Some(folded_name(name)),
            }),
            [Expression::Var(all)] if all.this == ALL_WORD => {
                Some(SessionStatement::Close { name: None })
            }
            _ => None,
        },
        DEALLOCATE_KIND => match operands.as_slice() {
            [Expression::Identifier(name)] => Some(SessionStatement::Deallocate {
                name: Some(folded_name(name)),
            }),
            [Expression::Var(all)] if all.this == ALL_WORD => {
                Some(SessionStatement::Deallocate { name: None })
            }
            _ => None,
        },
        DISCARD_KIND => match operands.as_slice() {
            [Expression::Var(target)] => Some(SessionStatement::Discard {
                target: target.this.clone(),
            }),
            _ => None,
        },
        _ => None,
    }
}
