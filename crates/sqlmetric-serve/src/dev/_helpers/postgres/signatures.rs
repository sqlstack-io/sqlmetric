//! `format_type` and `quote_ident` as PostgreSQL 17 writes them, over the recorded `pg_type` and `pg_namespace`, and the elements of an array as PostgreSQL writes it.

use std::collections::HashMap;

use crate::dev::_helpers::postgres::recorded_catalog::recorded_catalog;
use crate::dev::constants::{
    BIT_OID, BPCHAR_NAME, BPCHAR_OID, INTERVAL_FIELDS, INTERVAL_FULL_PRECISION,
    INTERVAL_FULL_RANGE, INTERVAL_OID, INTERVAL_RANGE_SHIFT, NO_TYPE, NUMERIC_OID,
    NUMERIC_PRECISION_MASK, NUMERIC_PRECISION_SHIFT, NUMERIC_SCALE_MASK, NUMERIC_SCALE_SIGN,
    PG_CATALOG, PLAIN_STORAGE, QUOTED_BIT_NAME, QUOTED_KEYWORDS, SCHEMA, SQL_TYPE_NAMES, TIME_OID,
    TIMESTAMP_OID, TIMESTAMPTZ_OID, TIMETZ_OID, UNKNOWN_TYPE, VARBIT_OID, VARCHAR_OID, VARHDRSZ,
};
use crate::dev::models::RecordedRelation;

/// A `pg_type` row as `format_type` reads it.
#[derive(Debug)]
pub(crate) struct RecordedType {
    name: String,
    schema: Option<String>,
    element: i64,
    true_array: bool,
}

/// `format_type(oid, modifier)` over the recorded catalog's types, read once, as PostgreSQL writes it; `???` for every oid when the recorded catalog cannot be read.
pub(crate) fn written_type(oid: i64, modifier: Option<i64>) -> String {
    let types: &HashMap<i64, RecordedType> = recorded_types();
    match modifier {
        Some(modifier) => format_type_modified(types, oid, modifier),
        None => format_type(types, oid),
    }
}

/// The recorded catalog's types by their oids, read once; none when the recorded catalog cannot be read.
pub(crate) fn recorded_types() -> &'static HashMap<i64, RecordedType> {
    static TYPES: std::sync::OnceLock<HashMap<i64, RecordedType>> = std::sync::OnceLock::new();
    TYPES.get_or_init(|| {
        let Ok(recorded) = recorded_catalog() else {
            return HashMap::new();
        };
        match (recorded.get("pg_type"), recorded.get("pg_namespace")) {
            (Some(rows), Some(namespaces)) => types(rows, namespaces),
            _ => HashMap::new(),
        }
    })
}

/// Each row of `rows`, the recorded `pg_type`, by its oid, with the name of its schema in `namespaces`, the recorded `pg_namespace`, when the default `search_path` does not find it, so `format_type` qualifies it as PostgreSQL does.
fn types(rows: &RecordedRelation, namespaces: &RecordedRelation) -> HashMap<i64, RecordedType> {
    let mut schemas: HashMap<i64, String> = HashMap::new();
    for row in &namespaces.rows {
        if let [Some(oid), Some(name)] = values(namespaces, row, ["oid", "nspname"])
            && let Ok(oid) = oid.parse::<i64>()
            && name != PG_CATALOG
            && name != SCHEMA
        {
            schemas.insert(oid, name.to_owned());
        }
    }
    let mut types: HashMap<i64, RecordedType> = HashMap::new();
    for row in &rows.rows {
        let [oid, name, element, storage, namespace] = values(
            rows,
            row,
            ["oid", "typname", "typelem", "typstorage", "typnamespace"],
        );
        if let (Some(oid), Some(name)) = (number(oid), name) {
            types.insert(
                oid,
                RecordedType {
                    name: name.to_owned(),
                    schema: number(namespace).and_then(|oid| schemas.get(&oid).cloned()),
                    element: number(element).unwrap_or(0),
                    true_array: storage != Some(PLAIN_STORAGE),
                },
            );
        }
    }
    types
}

/// The values `row` of `relation` holds in its columns `names`, each none when NULL or not recorded.
pub(crate) fn values<'a, const N: usize>(
    relation: &RecordedRelation,
    row: &'a [Option<String>],
    names: [&str; N],
) -> [Option<&'a str>; N] {
    names.map(|name| row.get(column_index(relation, name)?)?.as_deref())
}

/// Where `relation` holds its column `name`.
fn column_index(relation: &RecordedRelation, name: &str) -> Option<usize> {
    relation
        .columns
        .iter()
        .position(|(column, _)| column == name)
}

/// The number `text` writes, none when NULL or not a number.
pub(crate) fn number(text: Option<&str>) -> Option<i64> {
    let Ok(number) = text?.parse::<i64>() else {
        return None;
    };
    Some(number)
}

/// The type `oid` as `format_type` writes it: by its SQL name where it has one, an array, a type with an element type that is not stored inline, as its element type followed by `[]`, and anything else by its `typname`, quoted where PostgreSQL would quote it.
pub(crate) fn format_type(types: &HashMap<i64, RecordedType>, oid: i64) -> String {
    if oid == 0 {
        return NO_TYPE.to_string();
    }
    if let Some((_, name)) = SQL_TYPE_NAMES.iter().find(|(known, _)| *known == oid) {
        return (*name).to_string();
    }
    match types.get(&oid) {
        Some(found) if found.true_array && found.element != 0 => {
            format!("{}[]", format_type(types, found.element))
        }
        Some(found) => match &found.schema {
            Some(schema) => format!(
                "{}.{}",
                quote_identifier(schema),
                quote_identifier(&found.name)
            ),
            None => quote_identifier(&found.name),
        },
        None => UNKNOWN_TYPE.to_string(),
    }
}

/// The type `oid` as `format_type` writes it with the type modifier `modifier`, such as `character varying(20)` for 1043 and 24, or `numeric(10,2)`; a type without one, or a modifier of -1, is written by its name alone, except that PostgreSQL writes `character` given -1 as `bpchar` and `bit` as `"bit"`.
fn format_type_modified(types: &HashMap<i64, RecordedType>, oid: i64, modifier: i64) -> String {
    if let Some(found) = types.get(&oid)
        && found.true_array
        && found.element != 0
    {
        return format!("{}[]", format_type_modified(types, found.element, modifier));
    }
    if oid == BPCHAR_OID && modifier < 0 {
        return BPCHAR_NAME.to_string();
    }
    if oid == BIT_OID && modifier < 0 {
        return QUOTED_BIT_NAME.to_string();
    }
    let name: String = format_type(types, oid);
    let written: Option<String> = match oid {
        BPCHAR_OID | VARCHAR_OID if modifier >= VARHDRSZ => Some((modifier - VARHDRSZ).to_string()),
        NUMERIC_OID if modifier >= VARHDRSZ => {
            let packed: i64 = modifier - VARHDRSZ;
            Some(format!(
                "{},{}",
                (packed >> NUMERIC_PRECISION_SHIFT) & NUMERIC_PRECISION_MASK,
                ((packed & NUMERIC_SCALE_MASK) ^ NUMERIC_SCALE_SIGN) - NUMERIC_SCALE_SIGN
            ))
        }
        INTERVAL_OID if modifier >= 0 => return interval_type(modifier),
        BIT_OID | VARBIT_OID | TIME_OID | TIMESTAMP_OID | TIMESTAMPTZ_OID | TIMETZ_OID
            if modifier >= 0 =>
        {
            Some(modifier.to_string())
        }
        _ => None,
    };
    match (written, name.split_once(' ')) {
        (None, _) => name,
        (Some(written), Some((first, rest)))
            if matches!(oid, TIME_OID | TIMESTAMP_OID | TIMESTAMPTZ_OID | TIMETZ_OID) =>
        {
            format!("{first}({written}) {rest}")
        }
        (Some(written), _) => format!("{name}({written})"),
    }
}

/// `interval` as `format_type` writes it with the type modifier `modifier`: the fields it names, such as `interval day to second`, then its precision, such as `interval(0)`, when it gives one.
fn interval_type(modifier: i64) -> String {
    let range: i64 = (modifier >> INTERVAL_RANGE_SHIFT) & INTERVAL_FULL_RANGE;
    let precision: i64 = modifier & INTERVAL_FULL_PRECISION;
    let fields: &str = INTERVAL_FIELDS
        .iter()
        .find(|(bits, _)| *bits == range)
        .map_or("", |(_, fields)| *fields);
    if precision == INTERVAL_FULL_PRECISION {
        format!("interval{fields}")
    } else {
        format!("interval{fields}({precision})")
    }
}

/// `identifier` as `quote_identifier` writes it: bare when it is lowercase letters, digits and underscores, starts with a letter or an underscore, and is no keyword PostgreSQL reserves in any context, and otherwise double-quoted.
pub(crate) fn quote_identifier(identifier: &str) -> String {
    let bare: bool = identifier
        .chars()
        .next()
        .is_some_and(|first: char| first.is_ascii_lowercase() || first == '_')
        && identifier
            .chars()
            .all(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
        && !QUOTED_KEYWORDS.contains(&identifier);
    if bare {
        identifier.to_string()
    } else {
        format!("\"{}\"", identifier.replace('"', "\"\""))
    }
}
