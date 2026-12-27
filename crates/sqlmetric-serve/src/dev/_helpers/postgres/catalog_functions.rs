//! What the catalog functions clients call over `pg_catalog` answer from the recorded catalog: who owns an object, a constraint's or an index's definition, a column's description, and a type's precision and scale.

use std::collections::{BTreeMap, HashMap};

use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{
    DATE_TYPE_OID, DEFAULT_SECOND_PLACES, INTEGER_TYPE_OIDS, INTERVAL_PRECISION_MASK,
    INTERVAL_TYPE_OID, NO_TYPE_MODIFIER, NUMBER_TYPE_BITS, NUMERIC_OID, NUMERIC_PRECISION_MASK,
    NUMERIC_PRECISION_SHIFT, PG_CATALOG, PG_CLASS_OID, RECORDED_TRUE, SIZE_UNITS, TIME_TYPE_OIDS,
    VARHDRSZ, WHOLE_OBJECT,
};
use crate::dev::models::IndexColumns;
use crate::dev::models::RecordedRelation;

/// The name `pg_get_userbyid(oid)` answers over the recorded catalog's roles, read once, as PostgreSQL answers it: `unknown (OID=…)` for an oid that is no recorded role.
pub(crate) fn role_name(oid: i64) -> String {
    static ROLES: std::sync::OnceLock<BTreeMap<i64, String>> = std::sync::OnceLock::new();
    ROLES
        .get_or_init(|| match recorded_catalog() {
            Ok(recorded) => by_oid(&recorded, "pg_authid", "rolname").unwrap_or_default(),
            Err(_) => BTreeMap::new(),
        })
        .get(&oid)
        .cloned()
        .unwrap_or_else(|| format!("unknown (OID={oid})"))
}

/// `_pg_numeric_precision(type, modifier)`, as PostgreSQL 17 defines it: the bits of a `smallint`, `integer`, `bigint`, `real` or `double precision`, and a `numeric`'s precision from its modifier, none when it has none.
pub(crate) fn numeric_precision(type_oid: i64, modifier: i64) -> Option<i64> {
    match type_oid {
        NUMERIC_OID if modifier == NO_TYPE_MODIFIER => None,
        NUMERIC_OID => {
            Some(((modifier - VARHDRSZ) >> NUMERIC_PRECISION_SHIFT) & NUMERIC_PRECISION_MASK)
        }
        _ => NUMBER_TYPE_BITS
            .iter()
            .find(|(oid, _)| *oid == type_oid)
            .map(|(_, bits)| *bits),
    }
}

/// `_pg_numeric_scale(type, modifier)`, as PostgreSQL 17 defines it: 0 for an integer type, and a `numeric`'s scale from its modifier, none when it has none.
pub(crate) fn numeric_scale(type_oid: i64, modifier: i64) -> Option<i64> {
    match type_oid {
        NUMERIC_OID if modifier == NO_TYPE_MODIFIER => None,
        NUMERIC_OID => Some((modifier - VARHDRSZ) & NUMERIC_PRECISION_MASK),
        _ => INTEGER_TYPE_OIDS.contains(&type_oid).then_some(0),
    }
}

/// `_pg_datetime_precision(type, modifier)`, as PostgreSQL 17 defines it: 0 for a `date`, the places of a time or timestamp's seconds, 6 when it declares none, and of an interval's, from the low bits of its modifier.
pub(crate) fn datetime_precision(type_oid: i64, modifier: i64) -> Option<i64> {
    let declared: i64 = match type_oid {
        DATE_TYPE_OID => return Some(0),
        INTERVAL_TYPE_OID => match modifier & INTERVAL_PRECISION_MASK {
            _ if modifier < 0 => DEFAULT_SECOND_PLACES,
            INTERVAL_PRECISION_MASK => DEFAULT_SECOND_PLACES,
            places => places,
        },
        _ if TIME_TYPE_OIDS.contains(&type_oid) => match modifier < 0 {
            true => DEFAULT_SECOND_PLACES,
            false => modifier,
        },
        _ => return None,
    };
    Some(declared)
}

/// Each value of `relation`'s column `column`, by the row's `oid`.
fn by_oid(
    recorded: &BTreeMap<String, RecordedRelation>,
    relation: &str,
    column: &str,
) -> Result<BTreeMap<i64, String>, String> {
    let relation: &RecordedRelation = recorded
        .get(relation)
        .ok_or_else(|| format!("no recorded {relation}"))?;
    let (oid, column) = (place(relation, "oid")?, place(relation, column)?);
    Ok(relation
        .rows
        .iter()
        .filter_map(
            |row: &Vec<Option<String>>| match row.get(oid)?.as_deref()?.parse::<i64>() {
                Ok(oid) => Some((oid, row.get(column)?.clone()?)),
                Err(_) => None,
            },
        )
        .collect())
}

/// The position of `relation`'s column `name`.
fn place(relation: &RecordedRelation, name: &str) -> Result<usize, String> {
    relation
        .columns
        .iter()
        .position(|(column, _): &(String, String)| column == name)
        .ok_or_else(|| format!("the recorded catalog lacks {name}"))
}

/// Each recorded primary key's and unique constraint's definition, by the constraint's oid, as `pg_get_constraintdef` writes it, such as `PRIMARY KEY (oid)`; the system catalogs have no other kind.
pub(crate) fn constraint_definitions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<i64, String>, String> {
    let (Some(constraints), Some(attributes)) =
        (recorded.get("pg_constraint"), recorded.get("pg_attribute"))
    else {
        return Ok(BTreeMap::new());
    };
    let (relation, number, name) = (
        place(attributes, "attrelid")?,
        place(attributes, "attnum")?,
        place(attributes, "attname")?,
    );
    let names: HashMap<(String, String), String> = attributes
        .rows
        .iter()
        .filter_map(|row: &Vec<Option<String>>| {
            Some((
                (row.get(relation)?.clone()?, row.get(number)?.clone()?),
                row.get(name)?.clone()?,
            ))
        })
        .collect();
    let (oid, kind, table, keys) = (
        place(constraints, "oid")?,
        place(constraints, "contype")?,
        place(constraints, "conrelid")?,
        place(constraints, "conkey")?,
    );
    let mut definitions: BTreeMap<i64, String> = BTreeMap::new();
    for row in &constraints.rows {
        let value = |index: usize| row.get(index).cloned().flatten();
        let (Some(constraint), Some(kind), Some(table), Some(keys)) =
            (value(oid), value(kind), value(table), value(keys))
        else {
            continue;
        };
        let written: &str = match kind.as_str() {
            "p" => "PRIMARY KEY",
            "u" => "UNIQUE",
            _ => continue,
        };
        let columns: Vec<String> = keys
            .trim_matches(['{', '}'])
            .split(',')
            .filter_map(|key: &str| names.get(&(table.clone(), key.to_string())))
            .map(|column: &String| quote_identifier(column))
            .collect();
        if let Ok(constraint) = constraint.parse::<i64>() {
            definitions.insert(constraint, format!("{written} ({})", columns.join(", ")));
        }
    }
    Ok(definitions)
}

/// The rows of `recorded`'s `relation`, each value of `columns` by its name.
fn rows_of<'a>(
    recorded: &'a BTreeMap<String, RecordedRelation>,
    relation: &str,
    columns: &[&str],
) -> Result<Vec<Vec<Option<&'a str>>>, String> {
    let relation: &RecordedRelation = recorded
        .get(relation)
        .ok_or_else(|| format!("no recorded {relation}"))?;
    let places: Vec<usize> = columns
        .iter()
        .map(|column: &&str| place(relation, column))
        .collect::<Result<_, _>>()?;
    Ok(relation
        .rows
        .iter()
        .map(|row: &Vec<Option<String>>| values_at(row, &places))
        .collect())
}

/// The values of `row` at `places`, in their order.
fn values_at<'a>(row: &'a [Option<String>], places: &[usize]) -> Vec<Option<&'a str>> {
    places
        .iter()
        .map(|index: &usize| row.get(*index).and_then(Option::as_deref))
        .collect()
}

/// Each recorded index, by its oid, as `pg_get_indexdef` writes it: whether it is unique, its name, its table's schema and name, its access method and its columns, each quoted where PostgreSQL would quote it. Every recorded index is one of plain columns with their default operator classes.
pub(crate) fn index_definitions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<i64, IndexColumns>, String> {
    let names =
        |relation: &str, key: &str, name: &str| -> Result<BTreeMap<String, String>, String> {
            Ok(rows_of(recorded, relation, &[key, name])?
                .into_iter()
                .filter_map(|row: Vec<Option<&str>>| {
                    Some((
                        row.first().copied().flatten()?.to_string(),
                        row.get(1).copied().flatten()?.to_string(),
                    ))
                })
                .collect())
        };
    let (schemas, methods) = (
        names("pg_namespace", "oid", "nspname")?,
        names("pg_am", "oid", "amname")?,
    );
    let relations: BTreeMap<String, (String, String, String)> = rows_of(
        recorded,
        "pg_class",
        &["oid", "relname", "relnamespace", "relam"],
    )?
    .into_iter()
    .filter_map(|row: Vec<Option<&str>>| {
        let [oid, name, schema, method] = row.as_slice() else {
            return None;
        };
        Some((
            (*oid)?.to_string(),
            (
                (*name)?.to_string(),
                (*schema)?.to_string(),
                (*method)?.to_string(),
            ),
        ))
    })
    .collect();
    let attributes: BTreeMap<(String, String), String> =
        rows_of(recorded, "pg_attribute", &["attrelid", "attnum", "attname"])?
            .into_iter()
            .filter_map(|row: Vec<Option<&str>>| {
                let [table, number, name] = row.as_slice() else {
                    return None;
                };
                Some((
                    ((*table)?.to_string(), (*number)?.to_string()),
                    (*name)?.to_string(),
                ))
            })
            .collect();
    let mut indexes: BTreeMap<i64, IndexColumns> = BTreeMap::new();
    for row in rows_of(
        recorded,
        "pg_index",
        &["indexrelid", "indrelid", "indisunique", "indkey"],
    )? {
        let [Some(index), Some(table), Some(unique), Some(keys)] = row.as_slice() else {
            continue;
        };
        let (Some((name, _, method)), Some((table_name, schema, _))) =
            (relations.get(*index), relations.get(*table))
        else {
            continue;
        };
        let Ok(oid) = index.parse::<i64>() else {
            continue;
        };
        indexes.insert(
            oid,
            IndexColumns {
                unique: *unique == RECORDED_TRUE,
                name: quote_identifier(name),
                schema: schemas.get(schema).cloned().unwrap_or_default(),
                table: quote_identifier(table_name),
                method: methods.get(method).cloned().unwrap_or_default(),
                columns: keys
                    .split_whitespace()
                    .map(|key: &str| index_column(&attributes, table, key))
                    .collect(),
            },
        );
    }
    Ok(indexes)
}

/// The quoted name of the column numbered `key` of the table at oid `table`, empty when there is none.
fn index_column(attributes: &BTreeMap<(String, String), String>, table: &str, key: &str) -> String {
    attributes
        .get(&(table.to_string(), key.to_string()))
        .map(|column: &String| quote_identifier(column))
        .unwrap_or_default()
}

/// Each recorded whole object's description, by its oid and its catalog's oid, which `obj_description` answers.
pub(crate) fn object_descriptions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<(i64, i64), String>, String> {
    Ok(rows_of(
        recorded,
        "pg_description",
        &["objoid", "classoid", "objsubid", "description"],
    )?
    .into_iter()
    .filter_map(|row: Vec<Option<&str>>| {
        let [Some(object), Some(catalog), Some(part), Some(text)] = row.as_slice() else {
            return None;
        };
        if *part != WHOLE_OBJECT {
            return None;
        }
        match (object.parse::<i64>(), catalog.parse::<i64>()) {
            (Ok(object), Ok(catalog)) => Some(((object, catalog), (*text).to_string())),
            _ => None,
        }
    })
    .collect())
}

/// What `pg_size_pretty` writes for `size` bytes: bytes below 10 kB, then halved and rounded into the largest unit below 20,480 of it, as PostgreSQL 17 writes it.
pub(crate) fn size_pretty(size: i64) -> String {
    let mut size: i64 = size;
    let mut unit: usize = 0;
    while unit + 1 < SIZE_UNITS.len() && size.unsigned_abs() >= SIZE_UNITS[unit].1 {
        size /= if unit == 0 { 1 << 9 } else { 1 << 10 };
        unit += 1;
    }
    let shown: i64 = if unit == 0 {
        size
    } else {
        (size + size.signum()) / 2
    };
    format!("{shown} {}", SIZE_UNITS[unit].0)
}

/// Each recorded column's description, by its table's oid and its number, which `col_description` answers.
pub(crate) fn column_descriptions(
    recorded: &BTreeMap<String, RecordedRelation>,
) -> Result<BTreeMap<(i64, i64), String>, String> {
    let class: String = PG_CLASS_OID.to_string();
    Ok(rows_of(
        recorded,
        "pg_description",
        &["objoid", "classoid", "objsubid", "description"],
    )?
    .into_iter()
    .filter_map(|row: Vec<Option<&str>>| {
        let [Some(object), Some(catalog), Some(part), Some(text)] = row.as_slice() else {
            return None;
        };
        if *catalog != class || *part == WHOLE_OBJECT {
            return None;
        }
        match (object.parse::<i64>(), part.parse::<i64>()) {
            (Ok(object), Ok(part)) => Some(((object, part), (*text).to_string())),
            _ => None,
        }
    })
    .collect())
}

/// What `pg_get_indexdef` writes for `index`: its `CREATE INDEX` statement for `number` 0, leaving out `pg_catalog`, which is on the search path, when `pretty`, and the name of its column `number` otherwise, empty for a number that names none, as a negative one does.
pub(crate) fn index_definition(index: &IndexColumns, number: i64, pretty: bool) -> String {
    if number != 0 {
        let column: Option<&String> = match usize::try_from(number - 1) {
            Ok(position) => index.columns.get(position),
            Err(_) => None,
        };
        return column.cloned().unwrap_or_default();
    }
    let table: String = if pretty && index.schema == PG_CATALOG {
        index.table.clone()
    } else {
        format!("{}.{}", quote_identifier(&index.schema), index.table)
    };
    format!(
        "CREATE {}INDEX {} ON {table} USING {} ({})",
        if index.unique { "UNIQUE " } else { "" },
        index.name,
        index.method,
        index.columns.join(", ")
    )
}
