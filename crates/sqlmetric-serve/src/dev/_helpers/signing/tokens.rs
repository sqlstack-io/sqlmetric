//! Reading a tokens file's entries: each caller's token hash, name and context.

use std::collections::BTreeMap;

use sqlmetric::context::models::ContextValue;
use sqlmetric::context::types::QueryContext;

use crate::dev::constants::{CONTEXT_KEY, NAME_KEY, SHA256_HEX_DIGITS, TOKENS_TABLE};
use crate::dev::models::Caller;

/// The caller `entry` names under `key`, its token's SHA-256 in hex; why not, without quoting `key`.
pub(crate) fn token_caller(key: &str, entry: &toml::Value) -> Result<Caller, String> {
    let token_sha256: [u8; 32] = sha256_bytes(key).ok_or_else(|| {
        format!(
            "a key of [{TOKENS_TABLE}] is not a SHA-256 in hex ({SHA256_HEX_DIGITS} hex digits); write the hash of each token, never the token"
        )
    })?;
    let toml::Value::Table(fields) = entry else {
        return Err(format!(
            "an entry of [{TOKENS_TABLE}] is not a table with a name"
        ));
    };
    let Some(toml::Value::String(name)) = fields.get(NAME_KEY) else {
        return Err(format!(
            "an entry of [{TOKENS_TABLE}] has no {NAME_KEY} string"
        ));
    };
    if name.is_empty() {
        return Err(format!(
            "an entry of [{TOKENS_TABLE}] has an empty {NAME_KEY}"
        ));
    }
    if fields
        .keys()
        .any(|field| field != NAME_KEY && field != CONTEXT_KEY)
    {
        return Err(format!(
            "caller \"{name}\" has a key other than {NAME_KEY} and {CONTEXT_KEY}"
        ));
    }
    let context: QueryContext = match fields.get(CONTEXT_KEY) {
        None => QueryContext::new(),
        Some(toml::Value::Table(values)) => caller_context(name, values)?,
        Some(_) => {
            return Err(format!("caller \"{name}\"'s {CONTEXT_KEY} is not a table"));
        }
    };
    Ok(Caller {
        token_sha256,
        name: name.clone(),
        context,
    })
}

/// The context `values` gives caller `name`: each text, whole number or boolean as the context value of its type.
fn caller_context(name: &str, values: &toml::Table) -> Result<QueryContext, String> {
    let mut context: BTreeMap<String, ContextValue> = BTreeMap::new();
    for (key, value) in values {
        let value: ContextValue = match value {
            toml::Value::String(text) => ContextValue::Text(text.clone()),
            toml::Value::Integer(number) => ContextValue::Integer(*number),
            toml::Value::Boolean(flag) => ContextValue::Boolean(*flag),
            _ => {
                return Err(format!(
                    "caller \"{name}\"'s {CONTEXT_KEY} value {key} is a {}; give text, a whole number or a boolean",
                    value.type_str()
                ));
            }
        };
        context.insert(key.clone(), value);
    }
    Ok(context)
}

/// `message` with each part it quotes between backticks, such as a duplicated key, which may be a hash or a token pasted in place of one, written as `…`.
pub(crate) fn redacted(message: &str) -> String {
    message
        .split('`')
        .enumerate()
        .map(|(index, part)| {
            if index.is_multiple_of(2) {
                part
            } else {
                "`…`"
            }
        })
        .collect()
}

/// The 32 bytes `hex` writes, in either case; none unless it is exactly 64 hex digits.
fn sha256_bytes(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != SHA256_HEX_DIGITS || !hex.bytes().all(|digit| digit.is_ascii_hexdigit()) {
        return None;
    }
    let mut bytes: [u8; 32] = [0; 32];
    for (byte, pair) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
        *byte = (hex_digit(pair[0]) << 4) | hex_digit(pair[1]);
    }
    Some(bytes)
}

/// The value of the hex digit `digit`, which is one.
fn hex_digit(digit: u8) -> u8 {
    match digit {
        b'0'..=b'9' => digit - b'0',
        b'a'..=b'f' => digit - b'a' + 10,
        _ => digit - b'A' + 10,
    }
}
