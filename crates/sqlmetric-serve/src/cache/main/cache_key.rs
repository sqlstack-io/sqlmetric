//! `cache_key`: the key of an answer.

use std::fmt::Write;

use sha2::{Digest, Sha256};

/// The key of an answer that depends on exactly `parts`, such as the SQL, the data version and the engine version; parts are length-prefixed, so no two lists share a key.
pub fn cache_key(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update(part.len().to_le_bytes());
        hasher.update(part.as_bytes());
    }
    hasher
        .finalize()
        .iter()
        .fold(String::new(), |mut hex, byte| {
            let _ = write!(hex, "{byte:02x}");
            hex
        })
}
