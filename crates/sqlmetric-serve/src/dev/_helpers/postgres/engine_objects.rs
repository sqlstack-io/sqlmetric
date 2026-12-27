//! The catalog's functions, relations, types and schemas as the engine's reg types read and write them: by name along dev's search path, `pg_catalog` then `public`, and by oid, written as PostgreSQL's output functions write them.

use std::collections::HashMap;
use std::sync::Arc;

use sqlmetric_engine::{CatalogObjects, ObjectKind, Table, Value};

use crate::dev::_helpers::postgres::recorded_catalog::function_name;
use crate::dev::_helpers::postgres::signatures::{quote_identifier, written_type};
use crate::dev::constants::{FIRST_NORMAL_OID, PG_CATALOG, SCHEMA};

/// The schemas an unqualified name is looked up in, in order: dev's search path.
const SEARCHED_SCHEMAS: [&str; 2] = [PG_CATALOG, SCHEMA];

/// The objects of one kind, each by its schema and name, a function's name naming each function of it, and by its oid, a function's with the types of its arguments.
#[derive(Debug)]
pub(crate) struct NamedObjects {
    kind: ObjectKind,
    by_name: HashMap<(String, String), Vec<u32>>,
    by_oid: HashMap<u32, (String, String)>,
    arguments: HashMap<u32, Vec<u32>>,
}

impl CatalogObjects for NamedObjects {
    fn oids(&self, schema: Option<&str>, name: &str) -> Vec<u32> {
        let found = |schema: &str| {
            self.by_name
                .get(&(schema.to_owned(), name.to_owned()))
                .cloned()
                .unwrap_or_default()
        };
        match (self.kind, schema) {
            (ObjectKind::Namespace, _) => found(""),
            (_, Some(schema)) => found(schema),
            (ObjectKind::Function | ObjectKind::Procedure, None) => SEARCHED_SCHEMAS
                .iter()
                .flat_map(|schema| found(schema))
                .collect(),
            (_, None) => SEARCHED_SCHEMAS
                .iter()
                .map(|schema| found(schema))
                .find(|oids| !oids.is_empty())
                .unwrap_or_default(),
        }
    }

    fn text(&self, oid: u32) -> Option<String> {
        let (schema, name) = self.by_oid.get(&oid)?;
        Some(match self.kind {
            ObjectKind::Function => function_name(oid.cast_signed()),
            ObjectKind::Procedure => {
                let arguments: Vec<String> = self
                    .arguments
                    .get(&oid)
                    .into_iter()
                    .flatten()
                    .map(|argument| written_type(i64::from(*argument), None))
                    .collect();
                let named: String = match SEARCHED_SCHEMAS.contains(&schema.as_str()) {
                    true => quote_identifier(name),
                    false => format!("{}.{}", quote_identifier(schema), quote_identifier(name)),
                };
                format!("{named}({})", arguments.join(","))
            }
            ObjectKind::Type => written_type(i64::from(oid), None),
            ObjectKind::Namespace => quote_identifier(name),
            ObjectKind::Relation if self.oids(None, name) == [oid] => quote_identifier(name),
            ObjectKind::Relation => {
                format!("{}.{}", quote_identifier(schema), quote_identifier(name))
            }
        })
    }
}

/// The objects of `kind` in `pg_proc`, `pg_class`, `pg_type` or `pg_namespace` as `relation` finds them, each named in its schema as `pg_namespace` names it, a function with its `proargtypes`; none when a table or column is missing.
pub(crate) fn named_objects(
    kind: ObjectKind,
    relation: &dyn Fn(&str) -> Option<Arc<Table>>,
) -> Option<NamedObjects> {
    let namespaces: Arc<Table> = relation("pg_namespace")?;
    let schemas: HashMap<u32, String> = pairs(&namespaces, "oid", "nspname")?.into_iter().collect();
    let (table, name, namespace): (&str, &str, &str) = match kind {
        ObjectKind::Function | ObjectKind::Procedure => ("pg_proc", "proname", "pronamespace"),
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
    let arguments: HashMap<u32, Vec<u32>> = match kind {
        ObjectKind::Procedure => argument_types(&table)?,
        _ => HashMap::new(),
    };
    let mut objects = NamedObjects {
        kind,
        by_name: HashMap::new(),
        by_oid: HashMap::new(),
        arguments,
    };
    for (oid, name) in names {
        let schema: String = owners.get(&oid).cloned().unwrap_or_default();
        objects
            .by_name
            .entry((schema.clone(), name.clone()))
            .or_default()
            .push(oid);
        objects.by_oid.insert(oid, (schema, name));
    }
    Some(objects)
}

/// Each function's oid with the oids of its argument types, from `pg_proc`'s `proargtypes`.
fn argument_types(table: &Table) -> Option<HashMap<u32, Vec<u32>>> {
    let (oid, arguments): (usize, usize) = (column(table, "oid")?, column(table, "proargtypes")?);
    Some(
        table
            .rows
            .iter()
            .filter_map(|row| match (&row[oid], &row[arguments]) {
                (Value::Oid(oid), Value::Array(vector)) => Some((*oid, vector_oids(&vector.items))),
                _ => None,
            })
            .collect(),
    )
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

/// The oids an `oidvector` holds.
fn vector_oids(items: &[Value]) -> Vec<u32> {
    items
        .iter()
        .filter_map(|item| match item {
            Value::Oid(oid) => Some(*oid),
            _ => None,
        })
        .collect()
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

/// Each relation of `pg_class` by its oid, with whether a publication may hold it, as PostgreSQL 17's `is_publishable_class` decides: a permanent table or partitioned table created after the catalog's own objects.
pub(crate) fn publishable_relations(pg_class: &Table) -> Option<HashMap<u32, bool>> {
    let (oid, kind, persistence): (usize, usize, usize) = (
        column(pg_class, "oid")?,
        column(pg_class, "relkind")?,
        column(pg_class, "relpersistence")?,
    );
    Some(
        pg_class
            .rows
            .iter()
            .filter_map(|row| match (&row[oid], &row[kind], &row[persistence]) {
                (Value::Oid(oid), Value::Char(kind), Value::Char(persistence)) => Some((
                    *oid,
                    matches!(kind, b'r' | b'p') && *persistence == b'p' && *oid >= FIRST_NORMAL_OID,
                )),
                _ => None,
            })
            .collect(),
    )
}

/// The position of the column `name` in `table`.
fn column(table: &Table, name: &str) -> Option<usize> {
    table.columns.iter().position(|(each, _)| each == name)
}
