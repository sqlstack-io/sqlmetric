//! A value of a catalog type read from the text PostgreSQL 17 writes it as, with the bytes its send function writes.

use crate::values::models::{CatalogType, CatalogValue};

/// `text`, as PostgreSQL writes a value of `catalog_type`, read as one; a `regproc` is recorded as its oid and written as `regproc_text` names it. An `aclitem[]` is its text, which has no send function. An `anyarray` or an `inet` is never read, so a column of one is read only when every value is NULL. None when `text` is not a form the engine reads.
pub(crate) fn catalog_value(
    catalog_type: CatalogType,
    text: &str,
    regproc_text: &dyn Fn(u32) -> String,
) -> Option<CatalogValue> {
    let sent = |binary: Vec<u8>| {
        Some(CatalogValue {
            text: text.to_owned(),
            binary: Some(binary),
        })
    };
    match catalog_type {
        CatalogType::RegProc => {
            let oid: u32 = parsed(text)?;
            Some(CatalogValue {
                text: regproc_text(oid),
                binary: Some(oid.to_be_bytes().to_vec()),
            })
        }
        CatalogType::RegProcedure
        | CatalogType::RegType
        | CatalogType::RegClass
        | CatalogType::RegNamespace => None,
        CatalogType::Xid => sent(parsed::<u32>(text)?.to_be_bytes().to_vec()),
        CatalogType::PgLsn => {
            let (high, low) = text.split_once('/')?;
            let (Ok(high), Ok(low)) = (u64::from_str_radix(high, 16), u64::from_str_radix(low, 16))
            else {
                return None;
            };
            sent(((high << 32) | low).to_be_bytes().to_vec())
        }
        CatalogType::PgNodeTree => sent(text.as_bytes().to_vec()),
        CatalogType::AnyArray | CatalogType::Inet | CatalogType::TimeTz => None,
        CatalogType::Bytea => sent(hex_bytes(text.strip_prefix("\\x")?)?),
        CatalogType::AclitemArray => Some(CatalogValue {
            text: text.to_owned(),
            binary: None,
        }),
    }
}

/// `text` read as a `T`, none when it is not one.
fn parsed<T: std::str::FromStr>(text: &str) -> Option<T> {
    let Ok(value) = text.parse::<T>() else {
        return None;
    };
    Some(value)
}

/// The bytes of `hex`, two digits each.
fn hex_bytes(hex: &str) -> Option<Vec<u8>> {
    (0..hex.len())
        .step_by(2)
        .map(|at| {
            let Ok(byte) = u8::from_str_radix(hex.get(at..at + 2)?, 16) else {
                return None;
            };
            Some(byte)
        })
        .collect()
}
