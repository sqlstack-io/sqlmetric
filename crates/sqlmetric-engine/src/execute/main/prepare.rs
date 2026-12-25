//! `prepare`: a statement the engine answers, bound once for every execution.

use crate::bind::main::bind_select::bind_select;
use crate::bind::models::{BoundSelect, Unbound};
use crate::errors::EngineError;
use crate::execute::models::{Column, Prepared, Statement};
use crate::execute::types::Relations;
use crate::values::models::{PgType, Session};

/// `statement` prepared in `session` with parameters of `declared` types, none where the client left a type to infer, reading the tables `relations` holds, whose rows it keeps: none when the engine does not answer it, so it runs on the fallback whole, or PostgreSQL's error when PostgreSQL refuses it as it binds it.
pub fn prepare(
    statement: &Statement,
    declared: &[Option<PgType>],
    session: &Session,
    relations: &dyn Relations,
) -> Result<Option<Prepared>, EngineError> {
    match bind_select(&statement.tree, declared, session, relations) {
        Ok(select) => Ok(Some(prepared(select))),
        Err(Unbound::Unsupported) => Ok(None),
        Err(Unbound::Refused(error)) => Err(error),
    }
}

/// `select` with its columns described.
fn prepared(select: BoundSelect) -> Prepared {
    let columns: Vec<Column> = select
        .query
        .names
        .iter()
        .zip(&select.query.types)
        .map(|(name, sql_type)| Column {
            name: name.clone(),
            sql_type: *sql_type,
        })
        .collect();
    Prepared {
        columns,
        parameters: select.parameters.clone(),
        first_parameter: select.first_parameter,
        select,
    }
}
