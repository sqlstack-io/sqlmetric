//! The catalog's relations, types and schemas as the engine's reg types read and write them: by name along dev's search path, `pg_catalog` then `public`, and by oid, written as PostgreSQL's output functions write them.

use std::collections::HashMap;
use std::sync::Arc;

use sqlmetric_engine::{CatalogObjects, ObjectKind, Table, Value};

use crate::dev::_helpers::postgres::signatures::{quote_identifier, written_type};
use crate::dev::constants::{PG_CATALOG, SCHEMA};

/// The schemas an unqualified name is looked up in, in order: dev's search path.
const SEARCHED_SCHEMAS: [&str; 2] = [PG_CATALOG, SCHEMA];

/// The objects of one kind, each by its schema and name and by its oid.
#[derive(Debug)]
pub(crate) struct NamedObjects {
    kind: ObjectKind,
    by_name: HashMap<(String, String), u32>,
    by_oid: HashMap<u32, (String, String)>,
}

impl CatalogObjects for NamedObjects {
    fn oid(&self, schema: Option<&str>, name: &str) -> Option<u32> {
        let found = |schema: &str| {
            self.by_name
                .get(&(schema.to_owned(), name.to_owned()))
                .copied()
        };
        match (self.kind, schema) {
            (ObjectKind::Namespace, _) => found(""),
            (_, Some(schema)) => found(schema),
            (_, None) => SEARCHED_SCHEMAS.iter().find_map(|schema| found(schema)),
        }
    }

    fn text(&self, oid: u32) -> Option<String> {
        let (schema, name) = self.by_oid.get(&oid)?;
        Some(match self.kind {
            ObjectKind::Type => written_type(i64::from(oid), None),
            ObjectKind::Namespace => quote_identifier(name),
            ObjectKind::Relation if self.oid(None, name) == Some(oid) => quote_identifier(name),
            ObjectKind::Relation => {
                format!("{}.{}", quote_identifier(schema), quote_identifier(name))
            }
        })
    }
}

/// The objects of `kind` in `pg_class`, `pg_type` or `pg_namespace` as `relation` finds them, each named in its schema as `pg_namespace` names it; none when a table or column is missing.
pub(crate) fn named_objects(
    kind: ObjectKind,
    relation: &dyn Fn(&str) -> Option<Arc<Table>>,
) -> Option<NamedObjects> {
    let namespaces: Arc<Table> = relation("pg_namespace")?;
    let schemas: HashMap<u32, String> = pairs(&namespaces, "oid", "nspname")?.into_iter().collect();
    let (table, name, namespace): (&str, &str, &str) = match kind {
        ObjectKind::Relation => ("pg_class", "relname", "relnamespace"),
        ObjectKind::Type => ("pg_type", "typname", "typnamespace"),
        ObjectKind::Namespace => ("pg_namespace", "nspname", "oid"),
    };
    let table: Arc<Table> = relation(table)?;
    let names: Vec<(u32, String)> = pairs(&table, "oid", name)?;
    let owners: HashMap<u32, String> = match kind {
        ObjectKind::Namespace => HashMap::new(),
        _ => oids(&table, namespace)?
            .into_iter()
            .filter_map(|(oid, owner)| Some((oid, schemas.get(&owner)?.clone())))
            .collect(),
    };
    let mut objects = NamedObjects {
        kind,
        by_name: HashMap::new(),
        by_oid: HashMap::new(),
    };
    for (oid, name) in names {
        let schema: String = owners.get(&oid).cloned().unwrap_or_default();
        objects.by_name.insert((schema.clone(), name.clone()), oid);
        objects.by_oid.insert(oid, (schema, name));
    }
    Some(objects)
}

/// Each row's oid in the column `oid` with its text in the column `name`, of the rows holding both.
fn pairs(table: &Table, oid: &str, name: &str) -> Option<Vec<(u32, String)>> {
    let (oid, name): (usize, usize) = (column(table, oid)?, column(table, name)?);
    Some(
        table
            .rows
            .iter()
            .filter_map(|row| match (&row[oid], &row[name]) {
                (Value::Oid(oid), Value::Text(name)) => Some((*oid, name.clone())),
                _ => None,
            })
            .collect(),
    )
}

/// Each row's oid with the oid in the column `owner`, of the rows holding both.
fn oids(table: &Table, owner: &str) -> Option<Vec<(u32, u32)>> {
    let (oid, owner): (usize, usize) = (column(table, "oid")?, column(table, owner)?);
    Some(
        table
            .rows
            .iter()
            .filter_map(|row| match (&row[oid], &row[owner]) {
                (Value::Oid(oid), Value::Oid(owner)) => Some((*oid, *owner)),
                _ => None,
            })
            .collect(),
    )
}

/// The position of the column `name` in `table`.
fn column(table: &Table, name: &str) -> Option<usize> {
    table.columns.iter().position(|(each, _)| each == name)
}
