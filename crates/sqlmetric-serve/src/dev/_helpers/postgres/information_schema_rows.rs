//! `information_schema`'s rows as PostgreSQL 17 answers them in the database clients connect to: the recorded system rows, naming that database where PostgreSQL named the one it recorded them from, and each semantic view, as a table of `public`, in `tables` and `columns`.

use arrow_pg::datatypes::into_pg_type;
use datafusion::arrow::datatypes::Field;
use datafusion::common::DataFusionError;

use crate::dev::_helpers::postgres::pg_catalog::{ListedView, row_of};
use crate::dev::constants::{
    CATALOG_COLUMN_SUFFIX, CATALOG_NAME, DATABASE, PG_CATALOG, RECORDED_DATABASE, SCHEMA,
};
use crate::dev::models::RecordedRelation;

/// The recorded rows of `relation`, a view of `information_schema`, with `DATABASE` in each `*_catalog` column (and `schemata.catalog_name`) where PostgreSQL wrote `RECORDED_DATABASE`, the database it was recorded in.
pub(crate) fn database_named(relation: &RecordedRelation) -> Vec<Vec<Option<String>>> {
    let catalogs: Vec<bool> = relation
        .columns
        .iter()
        .map(|(name, _): &(String, String)| {
            name.ends_with(CATALOG_COLUMN_SUFFIX) || name == CATALOG_NAME
        })
        .collect();
    relation
        .rows
        .iter()
        .map(|row: &Vec<Option<String>>| named_row(row, &catalogs))
        .collect()
}

/// `row` with `DATABASE` for `RECORDED_DATABASE` in each column `catalogs` marks.
fn named_row(row: &[Option<String>], catalogs: &[bool]) -> Vec<Option<String>> {
    row.iter()
        .zip(catalogs)
        .map(|(value, catalog): (&Option<String>, &bool)| match value {
            Some(name) if *catalog && name == RECORDED_DATABASE => Some(DATABASE.to_owned()),
            _ => value.clone(),
        })
        .collect()
}

/// The rows `views` add to `information_schema.tables`, `view` its name without the schema, or to `information_schema.columns`; none for another view.
pub(crate) fn information_schema_listing(
    view: &str,
    relation: &RecordedRelation,
    views: &[ListedView],
) -> Result<Vec<Vec<Option<String>>>, DataFusionError> {
    match view {
        "tables" => Ok(views
            .iter()
            .map(|(_, name, _)| table_row(relation, name))
            .collect()),
        "columns" => {
            let mut rows: Vec<Vec<Option<String>>> = Vec::new();
            for (_, name, fields) in views {
                for (position, field) in fields.iter().enumerate() {
                    rows.push(column_row(relation, (name, position, field))?);
                }
            }
            Ok(rows)
        }
        _ => Ok(Vec::new()),
    }
}

/// `information_schema.tables`' row for the view `name`, a table of `public` that PostgreSQL 17 shows a superuser as a base table it may insert into.
fn table_row(relation: &RecordedRelation, name: &str) -> Vec<Option<String>> {
    let values: Vec<(&str, String)> = [
        ("table_catalog", DATABASE),
        ("table_schema", SCHEMA),
        ("table_name", name),
        ("table_type", "BASE TABLE"),
        ("is_insertable_into", "YES"),
        ("is_typed", "NO"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_owned()))
    .collect();
    row_of(relation, &values)
}

/// `information_schema.columns`' row for `field`, the column at `position`, from 0, of the view `name`, as PostgreSQL 17 writes it for a column of a table with no default, typmod, collation of its own, identity or generation; refused for a type `column_type` does not know, so a statement reading it falls back.
fn column_row(
    relation: &RecordedRelation,
    (name, position, field): (&str, usize, &Field),
) -> Result<Vec<Option<String>>, DataFusionError> {
    let udt_name: String = into_pg_type(field.data_type())
        .map_err(|error| DataFusionError::Internal(error.to_string()))?
        .name()
        .to_owned();
    let facts: [Option<&str>; 6] = column_type(&udt_name).ok_or_else(|| {
        DataFusionError::Internal(format!("no information_schema facts for {udt_name}"))
    })?;
    let ordinal: String = (position + 1).to_string();
    let mut values: Vec<(&str, String)> = [
        ("table_catalog", DATABASE),
        ("table_schema", SCHEMA),
        ("table_name", name),
        ("column_name", field.name()),
        ("ordinal_position", &ordinal),
        (
            "is_nullable",
            if field.is_nullable() { "YES" } else { "NO" },
        ),
        ("udt_catalog", DATABASE),
        ("udt_schema", PG_CATALOG),
        ("udt_name", &udt_name),
        ("dtd_identifier", &ordinal),
        ("is_self_referencing", "NO"),
        ("is_identity", "NO"),
        ("identity_cycle", "NO"),
        ("is_generated", "NEVER"),
        ("is_updatable", "YES"),
    ]
    .into_iter()
    .map(|(name, value): (&str, &str)| (name, value.to_owned()))
    .collect();
    let typed = [
        "data_type",
        "character_octet_length",
        "numeric_precision",
        "numeric_precision_radix",
        "numeric_scale",
        "datetime_precision",
    ];
    for (column, value) in typed.into_iter().zip(facts) {
        if let Some(value) = value {
            values.push((column, value.to_owned()));
        }
    }
    Ok(row_of(relation, &values))
}

/// What PostgreSQL 17's `information_schema.columns` writes for a column of the type `udt_name` with no typmod: its `data_type`, `character_octet_length`, `numeric_precision`, `numeric_precision_radix`, `numeric_scale` and `datetime_precision`; none for a type dev does not list.
fn column_type(udt_name: &str) -> Option<[Option<&'static str>; 6]> {
    let text: Option<&str> = Some("1073741824");
    Some(match udt_name {
        "int2" => [
            Some("smallint"),
            None,
            Some("16"),
            Some("2"),
            Some("0"),
            None,
        ],
        "int4" => [
            Some("integer"),
            None,
            Some("32"),
            Some("2"),
            Some("0"),
            None,
        ],
        "int8" => [Some("bigint"), None, Some("64"), Some("2"), Some("0"), None],
        "float4" => [Some("real"), None, Some("24"), Some("2"), None, None],
        "float8" => [
            Some("double precision"),
            None,
            Some("53"),
            Some("2"),
            None,
            None,
        ],
        "numeric" => [Some("numeric"), None, None, Some("10"), None, None],
        "text" => [Some("text"), text, None, None, None, None],
        "varchar" => [Some("character varying"), text, None, None, None, None],
        "bool" => [Some("boolean"), None, None, None, None, None],
        "bytea" => [Some("bytea"), None, None, None, None, None],
        "date" => [Some("date"), None, None, None, None, Some("0")],
        "timestamp" => [
            Some("timestamp without time zone"),
            None,
            None,
            None,
            None,
            Some("6"),
        ],
        "timestamptz" => [
            Some("timestamp with time zone"),
            None,
            None,
            None,
            None,
            Some("6"),
        ],
        "time" => [
            Some("time without time zone"),
            None,
            None,
            None,
            None,
            Some("6"),
        ],
        "interval" => [Some("interval"), None, None, None, None, Some("6")],
        array if array.starts_with('_') => [Some("ARRAY"), None, None, None, None, None],
        _ => return None,
    })
}
