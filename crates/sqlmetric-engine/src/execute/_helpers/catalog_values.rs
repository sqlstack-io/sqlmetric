//! A value of a catalog type read from the text PostgreSQL 17 writes it as, with the bytes its send function writes.

use crate::values::models::{CatalogType, CatalogValue};

/// The type an array's elements take: its oid, and how one element's text is sent, none for `aclitem`, which has no send function.
type Element = (u32, fn(&str) -> Option<Option<Vec<u8>>>);

const TEXT: Element = (25, |item| Some(Some(item.as_bytes().to_vec())));
const NAME: Element = (19, |item| Some(Some(item.as_bytes().to_vec())));
const CHAR: Element = (18, |item| Some(Some(vec![char_byte(item)])));
const INT2: Element = (21, |item| {
    Some(Some(parsed::<i16>(item)?.to_be_bytes().to_vec()))
});
const OID: Element = (26, |item| {
    Some(Some(parsed::<u32>(item)?.to_be_bytes().to_vec()))
});
const FLOAT4: Element = (700, |item| {
    let value: f32 = match item {
        "NaN" => f32::NAN,
        "Infinity" => f32::INFINITY,
        "-Infinity" => f32::NEG_INFINITY,
        _ => parsed(item)?,
    };
    Some(Some(value.to_be_bytes().to_vec()))
});
const ACLITEM: Element = (1033, |_| Some(None));

/// `text`, as PostgreSQL writes a value of `catalog_type`, read as one; a `regproc` is recorded as its oid and written as `regproc_text` names it. None when `text` is not a form the engine reads, such as an array of more than one dimension.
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
        CatalogType::RegType | CatalogType::RegClass | CatalogType::RegNamespace => None,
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
        CatalogType::Bytea => sent(hex_bytes(text.strip_prefix("\\x")?)?),
        CatalogType::Int2Vector | CatalogType::OidVector => {
            let element: Element = match catalog_type {
                CatalogType::Int2Vector => INT2,
                _ => OID,
            };
            let items: Vec<Option<String>> = text
                .split(' ')
                .filter(|item| !item.is_empty())
                .map(|item| Some(item.to_owned()))
                .collect();
            sent(array_binary(&items, 0, true, element)??)
        }
        array => {
            let element: Element = match array {
                CatalogType::CharArray => CHAR,
                CatalogType::NameArray => NAME,
                CatalogType::TextArray => TEXT,
                CatalogType::Int2Array => INT2,
                CatalogType::Float4Array => FLOAT4,
                CatalogType::OidArray => OID,
                _ => ACLITEM,
            };
            let (lower, items): (i32, Vec<Option<String>>) = array_items(text)?;
            Some(CatalogValue {
                text: text.to_owned(),
                binary: array_binary(&items, lower, false, element)?,
            })
        }
    }
}

/// The byte of `text`, a `"char"` as `charout` writes it: `\` and three octal digits for a byte with its high bit set, else the byte, nothing for 0.
fn char_byte(text: &str) -> u8 {
    match text.as_bytes() {
        [b'\\', high, middle, low]
            if [high, middle, low]
                .iter()
                .all(|digit| (b'0'..=b'7').contains(digit)) =>
        {
            ((high - b'0') << 6) + ((middle - b'0') << 3) + (low - b'0')
        }
        bytes => bytes.first().copied().unwrap_or(0),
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

/// The bytes `array_send` writes for a one-dimensional array of `items`, NULL where none, from `lower`, each sent as `element` sends it; an empty array has no dimension unless `vector` says it is an `int2vector` or `oidvector`, which keep theirs. None when an item is not its element's text, and `Some(None)` when the element has no send function, which `array_send` looks up before reading any item, so even an empty or all-NULL `aclitem[]` has none.
fn array_binary(
    items: &[Option<String>],
    lower: i32,
    vector: bool,
    (element_oid, send): Element,
) -> Option<Option<Vec<u8>>> {
    if element_oid == ACLITEM.0 {
        return Some(None);
    }
    let dimensions: i32 = i32::from(vector || !items.is_empty());
    let nulls: i32 = i32::from(items.iter().any(Option::is_none));
    let length: i32 = parsed(&items.len().to_string())?;
    let mut bytes: Vec<u8> = [dimensions, nulls]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .chain(element_oid.to_be_bytes())
        .collect();
    if dimensions == 1 {
        bytes.extend(length.to_be_bytes());
        bytes.extend(lower.to_be_bytes());
    }
    for item in items {
        let Some(item) = item else {
            bytes.extend((-1i32).to_be_bytes());
            continue;
        };
        let Some(sent) = send(item)? else {
            return Some(None);
        };
        bytes.extend(parsed::<i32>(&sent.len().to_string())?.to_be_bytes());
        bytes.extend(sent);
    }
    Some(Some(bytes))
}

/// The lower bound and items of `text`, a one-dimensional array as `array_out` writes it: `[lower:upper]=` before the braces when the lower bound is not 1, each item quoted with backslash escapes when it must be, an unquoted `NULL` for NULL. None for any other form.
fn array_items(text: &str) -> Option<(i32, Vec<Option<String>>)> {
    let (lower, body): (i32, &str) = match text.strip_prefix('[') {
        Some(bounded) => {
            let (bounds, body) = bounded.split_once("]=")?;
            (parsed(bounds.split_once(':')?.0)?, body)
        }
        None => (1, text),
    };
    let inner: &str = body.strip_prefix('{')?.strip_suffix('}')?;
    if inner.is_empty() {
        return Some((lower, Vec::new()));
    }
    let mut items: Vec<Option<String>> = Vec::new();
    let mut chars = inner.chars().peekable();
    loop {
        let item: Option<String> = match chars.peek() {
            Some('"') => {
                chars.next();
                let mut item: String = String::new();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => item.push(chars.next()?),
                        other => item.push(other),
                    }
                }
                Some(item)
            }
            Some('{') => return None,
            _ => {
                let item: String = std::iter::from_fn(|| chars.next_if(|c| *c != ',')).collect();
                (!item.eq_ignore_ascii_case("NULL")).then_some(item)
            }
        };
        items.push(item);
        match chars.next() {
            Some(',') => {}
            None => return Some((lower, items)),
            Some(_) => return None,
        }
    }
}
