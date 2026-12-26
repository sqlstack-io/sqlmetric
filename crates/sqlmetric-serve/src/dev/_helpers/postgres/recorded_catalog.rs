//! `recorded_catalog`: PostgreSQL 17's catalog relations as `make pg-catalog-data` recorded them: each column's name and PostgreSQL type, and each row's values as the text PostgreSQL writes them.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, OnceLock};

use crate::dev::_helpers::postgres::signatures::quote_identifier;
use crate::dev::constants::{NO_FUNCTION, PG_CATALOG, RECORDED_CATALOG};
use crate::dev::models::{RecordedColumns, RecordedRelation};

/// The recorded catalog, read once, as `recorded_catalog` reads it, each function's name as a `regproc` writes it, and the oids of the functions of each name.
static RECORDED: OnceLock<Arc<BTreeMap<String, RecordedRelation>>> = OnceLock::new();
static FUNCTION_NAMES: OnceLock<Arc<HashMap<i32, String>>> = OnceLock::new();

/// Every recorded relation, by its name, read once: the recorded catalog is built into dev, so every session shares it.
pub(crate) fn recorded_catalog() -> Result<Arc<BTreeMap<String, RecordedRelation>>, String> {
    if let Some(recorded) = RECORDED.get() {
        return Ok(Arc::clone(recorded));
    }
    let recorded: Arc<BTreeMap<String, RecordedRelation>> = Arc::new(read_catalog()?);
    Ok(Arc::clone(RECORDED.get_or_init(|| recorded)))
}

/// The text a `regproc` of `oid` writes, as PostgreSQL's does: its function's name, qualified with `pg_catalog` when other functions share the name, each quoted as `quote_identifier` quotes it, `-` for 0, and the number for an oid that is no recorded function.
pub(crate) fn function_name(oid: i32) -> String {
    if oid == 0 {
        return NO_FUNCTION.to_string();
    }
    let names: &Arc<HashMap<i32, String>> = FUNCTION_NAMES.get_or_init(|| {
        Arc::new(match recorded_catalog() {
            Ok(recorded) => function_names(&recorded),
            Err(_) => HashMap::new(),
        })
    });
    names.get(&oid).cloned().unwrap_or_else(|| oid.to_string())
}

/// Each recorded function's name by its oid, qualified when it is overloaded.
fn function_names(recorded: &BTreeMap<String, RecordedRelation>) -> HashMap<i32, String> {
    let named: Vec<(i32, &str)> = named_functions(recorded);
    let mut uses: HashMap<&str, usize> = HashMap::new();
    for (_, function) in &named {
        *uses.entry(function).or_default() += 1;
    }
    named
        .iter()
        .map(|(oid, function): &(i32, &str)| {
            let written: String = if uses.get(function).copied().unwrap_or(0) > 1 {
                format!("{PG_CATALOG}.{}", quote_identifier(function))
            } else {
                quote_identifier(function)
            };
            (*oid, written)
        })
        .collect()
}

/// Each recorded function's oid and name.
fn named_functions(recorded: &BTreeMap<String, RecordedRelation>) -> Vec<(i32, &str)> {
    let Some(functions) = recorded.get("pg_proc") else {
        return Vec::new();
    };

    let at = |name: &str| {
        functions
            .columns
            .iter()
            .position(|(column, _)| column == name)
    };
    let (Some(oid), Some(name)) = (at("oid"), at("proname")) else {
        return Vec::new();
    };
    functions
        .rows
        .iter()
        .filter_map(|row: &Vec<Option<String>>| {
            let function: &str = row.get(name)?.as_deref()?;
            Some((integer(row.get(oid)?.as_deref()?)?, function))
        })
        .collect()
}

/// Every recorded relation, by its name, read from the files built into dev.
fn read_catalog() -> Result<BTreeMap<String, RecordedRelation>, String> {
    let mut relations: BTreeMap<String, RecordedRelation> = BTreeMap::new();
    for (name, recorded) in RECORDED_CATALOG {
        let mut lines = recorded.lines();
        let header: RecordedColumns = serde_json::from_str(lines.next().unwrap_or_default())
            .map_err(|error| unreadable(name, &error.to_string()))?;
        let rows: Vec<Vec<Option<String>>> = lines
            .map(serde_json::from_str::<Vec<Option<String>>>)
            .collect::<Result<_, _>>()
            .map_err(|error| unreadable(name, &error.to_string()))?;
        relations.insert(
            name.to_string(),
            RecordedRelation {
                columns: header.columns,
                rows,
            },
        );
    }
    Ok(relations)
}

/// A 32-bit integer, or an oid, which counts to 2^32 and is held as the signed integer of its bits.
fn integer(text: &str) -> Option<i32> {
    let wide: i64 = match text.parse::<i64>() {
        Ok(wide) => wide,
        Err(_) => return None,
    };
    match (i32::try_from(wide), u32::try_from(wide)) {
        (Ok(narrow), _) => Some(narrow),
        (Err(_), Ok(unsigned)) => Some(unsigned.cast_signed()),
        (Err(_), Err(_)) => None,
    }
}

/// The error for a recorded relation `name` that cannot be read.
fn unreadable(name: &str, error: &str) -> String {
    format!("the recorded pg_catalog.{name} cannot be read: {error}")
}
