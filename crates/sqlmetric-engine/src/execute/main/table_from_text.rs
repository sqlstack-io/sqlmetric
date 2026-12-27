//! `table_from_text`: a relation read from the text PostgreSQL 17 writes its values as.

use crate::constants::READ_TYPES;
use crate::execute::_helpers::catalog_values::catalog_value;
use crate::execute::models::Table;
use crate::values::main::type_facts::type_facts;
use crate::values::main::typed_from_text::typed_from_text;
use crate::values::models::{PgType, Session, SqlType, Value, Zone};

/// The relation of `columns`, each a name and its type as `format_type` writes it, and `rows`, each value as PostgreSQL writes it as text in UTC with the ISO `DateStyle`, or NULL, but a `regproc` recorded as its oid and written as `regproc_text` names it. A column of a type the engine does not compute with, or with a value its type does not read, is left untyped and its values NULL.
pub fn table_from_text(
    columns: &[(String, String)],
    rows: &[Vec<Option<String>>],
    regproc_text: &dyn Fn(u32) -> String,
) -> Table {
    let session: Session = Session {
        extra_float_digits: 1,
        time_zone: Some(Zone::Fixed(0)),
        iso_styles: true,
        now: 0,
        statement_now: 0,
    };
    let mut typed: Vec<(String, Option<SqlType>)> = Vec::with_capacity(columns.len());
    let mut values: Vec<Vec<Value>> = vec![Vec::with_capacity(columns.len()); rows.len()];
    for (index, (name, type_name)) in columns.iter().enumerate() {
        let pg_type: Option<PgType> = READ_TYPES
            .into_iter()
            .find(|pg_type| type_facts(*pg_type).name == type_name);
        let read: Option<Vec<Value>> = pg_type
            .and_then(|pg_type| column_values(rows, index, pg_type, (&session, regproc_text)));
        let sql_type: Option<SqlType> = read.as_ref().and(pg_type).map(|pg_type| SqlType {
            pg_type,
            typmod: -1,
            domain: None,
        });
        typed.push((name.clone(), sql_type));
        let column: Vec<Value> = read.unwrap_or_else(|| vec![Value::Null; rows.len()]);
        for (row, value) in values.iter_mut().zip(column) {
            row.push(value);
        }
    }
    Table {
        columns: typed,
        rows: values,
    }
}

/// The values of column `index` of `rows` read as `pg_type` in `session`; none when one is not a value of the type.
fn column_values(
    rows: &[Vec<Option<String>>],
    index: usize,
    pg_type: PgType,
    (session, regproc_text): (&Session, &dyn Fn(u32) -> String),
) -> Option<Vec<Value>> {
    let mut values: Vec<Value> = Vec::with_capacity(rows.len());
    for row in rows {
        values.push(match row.get(index).cloned().flatten() {
            None => Value::Null,
            Some(text) => match pg_type {
                PgType::Catalog(catalog_type) => {
                    Value::Catalog(Box::new(catalog_value(catalog_type, &text, regproc_text)?))
                }
                _ => match typed_from_text(&text, pg_type, session) {
                    Ok(value) => value,
                    Err(_) => return None,
                },
            },
        });
    }
    Some(values)
}
