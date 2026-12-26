//! The rows `sqlmetric dev` adds to `pg_catalog` as PostgreSQL 17 answers it in a new database: its own database in `pg_database`, copied from `postgres`'s row; each semantic view, as a table of `public`, in `pg_class`, `pg_attribute`, `pg_tables` and `information_schema`; and the settings it reports in `pg_settings`.

use std::collections::{BTreeMap, HashMap};

use sqlmetric_engine::{SqlType, type_oid};

use crate::dev::_helpers::postgres::information_schema_rows::information_schema_listing;
use crate::dev::constants::{
    BOOTSTRAP_SUPERUSER, BOOTSTRAP_SUPERUSER_OID, DATABASE, FIRST_NORMAL_OID,
    INFORMATION_SCHEMA_PREFIX, PUBLIC_NAMESPACE_OID, SCHEMA, SHOW_SETTINGS, TEMPLATE_DATABASE,
    VIEW_LISTINGS,
};
use crate::dev::models::RecordedRelation;

/// A semantic view as `pg_catalog` lists it: its oid, its name and its columns, each a name and the type the engine answers it as.
pub(crate) type ListedView = (String, String, Vec<(String, SqlType)>);

/// `views`, each a semantic view's name and columns, in the order of their names, each with its oid: the first after the database's for the first.
pub(crate) fn listed_views(mut views: Vec<(String, Vec<(String, SqlType)>)>) -> Vec<ListedView> {
    views.sort_by(|left, right| left.0.cmp(&right.0));
    views
        .into_iter()
        .enumerate()
        .map(|(index, (name, fields))| {
            let oid: u64 = u64::from(FIRST_NORMAL_OID) + 1 + index as u64;
            (oid.to_string(), name, fields)
        })
        .collect()
}

/// A recorded `pg_type` row as a column of its type takes it: `typlen`, `typbyval`, `typalign`, `typstorage` and `typcollation`.
type ColumnType = [Option<String>; 5];

/// The rows `views` add to the recorded relation `name`, one of `pg_class`, `pg_attribute`, `pg_tables` and `information_schema`'s `tables` and `columns`: a row per view, or per column of each, its type stored as `recorded`'s `pg_type` stores it; none for another relation.
pub(crate) fn view_listing(
    name: &str,
    relation: &RecordedRelation,
    views: &[ListedView],
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<Vec<Vec<Option<String>>>, String> {
    let row: fn(&RecordedRelation, &str, &str, usize) -> Vec<Option<String>> = match name {
        "pg_class" => class_row,
        "pg_tables" => table_row,
        "pg_attribute" => {
            let types: HashMap<String, ColumnType> = column_types(recorded)?;
            let mut rows: Vec<Vec<Option<String>>> = Vec::new();
            for (oid, _, columns) in views {
                for (position, column) in columns.iter().enumerate() {
                    rows.push(attribute_row(relation, (oid, position, column), &types));
                }
            }
            return Ok(rows);
        }
        _ => {
            return match name.strip_prefix(INFORMATION_SCHEMA_PREFIX) {
                Some(view) => information_schema_listing(view, relation, views),
                None => Ok(Vec::new()),
            };
        }
    };
    Ok(views
        .iter()
        .map(|(oid, view, columns)| row(relation, oid, view, columns.len()))
        .collect())
}

/// Each recorded type's storage, by its oid.
fn column_types(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<HashMap<String, ColumnType>, String> {
    let types: &RecordedRelation = recorded
        .get("pg_type")
        .ok_or_else(|| "no recorded pg_type".to_owned())?;
    let at = |name: &str| position(types, name);
    let (oid, length, by_value, align, storage, collation) = (
        at("oid")?,
        at("typlen")?,
        at("typbyval")?,
        at("typalign")?,
        at("typstorage")?,
        at("typcollation")?,
    );
    let value = |row: &[Option<String>], index: usize| row.get(index).cloned().flatten();
    Ok(types
        .rows
        .iter()
        .filter_map(|row: &Vec<Option<String>>| {
            Some((
                value(row, oid)?,
                [
                    value(row, length),
                    value(row, by_value),
                    value(row, align),
                    value(row, storage),
                    value(row, collation),
                ],
            ))
        })
        .collect())
}

/// The position of `relation`'s column `name`.
fn position(relation: &RecordedRelation, name: &str) -> Result<usize, String> {
    relation
        .columns
        .iter()
        .position(|(column, _): &(String, String)| column == name)
        .ok_or_else(|| format!("the recorded catalog lacks {name}"))
}

/// A row of `relation` holding `values` by column name, NULL in every other column.
pub(crate) fn row_of(
    relation: &RecordedRelation,
    values: &[(&str, String)],
) -> Vec<Option<String>> {
    relation
        .columns
        .iter()
        .map(|(column, _): &(String, String)| value_named(values, column))
        .collect()
}

/// The value named `column` of `values`, if there is one.
fn value_named(values: &[(&str, String)], column: &str) -> Option<String> {
    values
        .iter()
        .find(|(name, _): &&(&str, String)| *name == column)
        .map(|(_, value)| value.clone())
}

/// `pg_class`'s row for the view `name` at `oid` with `columns` columns: an ordinary table of `public`, owned by the bootstrap superuser, with no access method or storage, since a view stores nothing, and no indexes, rules, triggers or row security.
fn class_row(
    relation: &RecordedRelation,
    oid: &str,
    name: &str,
    columns: usize,
) -> Vec<Option<String>> {
    let values: Vec<(&str, String)> = [
        ("oid", oid),
        ("relname", name),
        ("relnamespace", &PUBLIC_NAMESPACE_OID.to_string()),
        ("reltype", "0"),
        ("reloftype", "0"),
        ("relowner", &BOOTSTRAP_SUPERUSER_OID.to_string()),
        ("relam", "0"),
        ("relfilenode", oid),
        ("reltablespace", "0"),
        ("relpages", "0"),
        ("reltuples", "-1"),
        ("relallvisible", "0"),
        ("reltoastrelid", "0"),
        ("relhasindex", "false"),
        ("relisshared", "false"),
        ("relpersistence", "p"),
        ("relkind", "r"),
        ("relnatts", &columns.to_string()),
        ("relchecks", "0"),
        ("relhasrules", "false"),
        ("relhastriggers", "false"),
        ("relhassubclass", "false"),
        ("relrowsecurity", "false"),
        ("relforcerowsecurity", "false"),
        ("relispopulated", "true"),
        ("relreplident", "d"),
        ("relispartition", "false"),
        ("relrewrite", "0"),
        ("relfrozenxid", "0"),
        ("relminmxid", "0"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_string()))
    .collect();
    row_of(relation, &values)
}

/// `pg_tables`' row for the view `name`.
fn table_row(
    relation: &RecordedRelation,
    _oid: &str,
    name: &str,
    _columns: usize,
) -> Vec<Option<String>> {
    let values: Vec<(&str, String)> = [
        ("schemaname", SCHEMA),
        ("tablename", name),
        ("tableowner", BOOTSTRAP_SUPERUSER),
        ("hasindexes", "false"),
        ("hasrules", "false"),
        ("hastriggers", "false"),
        ("rowsecurity", "false"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_string()))
    .collect();
    row_of(relation, &values)
}

/// `pg_attribute`'s row for the column `name` of `sql_type`, at `position`, from 0, of the view at `oid`, a column that may hold NULL, typed as clients receive it and stored as `types` stores its type.
fn attribute_row(
    relation: &RecordedRelation,
    (oid, position, (name, sql_type)): (&str, usize, &(String, SqlType)),
    types: &HashMap<String, ColumnType>,
) -> Vec<Option<String>> {
    let kind: String = type_oid(sql_type.pg_type).to_string();
    let [length, by_value, align, storage, collation] =
        types.get(&kind).cloned().unwrap_or_default();
    let mut values: Vec<(&str, String)> = [
        ("attrelid", oid),
        ("attname", name),
        ("atttypid", &kind),
        ("attnum", &(position + 1).to_string()),
        ("attcacheoff", "-1"),
        ("atttypmod", "-1"),
        ("attndims", "0"),
        ("attcompression", ""),
        ("attnotnull", "false"),
        ("atthasdef", "false"),
        ("atthasmissing", "false"),
        ("attidentity", ""),
        ("attgenerated", ""),
        ("attisdropped", "false"),
        ("attislocal", "true"),
        ("attinhcount", "0"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_string()))
    .collect();
    for (name, value) in [
        ("attlen", length),
        ("attbyval", by_value),
        ("attalign", align),
        ("attstorage", storage),
        ("attcollation", collation),
    ] {
        if let Some(value) = value {
            values.push((name, value));
        }
    }
    row_of(relation, &values)
}

/// The rows the database adds to the recorded relation `name` that no semantic view decides: its own `pg_database` row and its `pg_settings` rows; none for `pg_class`, `pg_attribute` and `pg_tables`, which list the views.
pub(crate) fn fixed_rows(
    name: &str,
    relation: &RecordedRelation,
) -> Option<Vec<Vec<Option<String>>>> {
    match name {
        _ if VIEW_LISTINGS.contains(&name) => None,
        "pg_database" => Some(database_rows(relation)),
        "pg_settings" => Some(
            SHOW_SETTINGS
                .iter()
                .map(|(_, setting, value)| setting_row(relation, setting, value))
                .collect(),
        ),
        _ => Some(Vec::new()),
    }
}

/// `pg_database`'s row for the database clients connect to: the recorded `postgres` database's, with the database's oid and name.
fn database_rows(relation: &RecordedRelation) -> Vec<Vec<Option<String>>> {
    let (Ok(oid), Ok(name)) = (position(relation, "oid"), position(relation, "datname")) else {
        return Vec::new();
    };
    relation
        .rows
        .iter()
        .filter(|row: &&Vec<Option<String>>| {
            row.get(name).cloned().flatten().as_deref() == Some(TEMPLATE_DATABASE)
        })
        .map(|row: &Vec<Option<String>>| {
            let mut row: Vec<Option<String>> = row.clone();
            for (index, value) in [
                (oid, FIRST_NORMAL_OID.to_string()),
                (name, DATABASE.to_string()),
            ] {
                if let Some(cell) = row.get_mut(index) {
                    *cell = Some(value);
                }
            }
            row
        })
        .collect()
}

/// `pg_settings`' row for the setting `name`, which the server reports as `value`: a text setting a client may change, at its default.
fn setting_row(relation: &RecordedRelation, name: &str, value: &str) -> Vec<Option<String>> {
    let values: Vec<(&str, String)> = [
        ("name", name),
        ("setting", value),
        ("context", "user"),
        ("vartype", "string"),
        ("source", "default"),
        ("boot_val", value),
        ("reset_val", value),
        ("pending_restart", "false"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_string()))
    .collect();
    row_of(relation, &values)
}
