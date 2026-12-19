//! Writing results.

use std::io::Write;

use serde::Serialize;

/// `value` as indented JSON with a final newline.
pub(crate) fn json_text(value: &impl Serialize) -> String {
    match serde_json::to_string_pretty(value) {
        Ok(text) => format!("{text}\n"),
        Err(error) => format!("{{\"error\": \"{error}\"}}\n"),
    }
}

/// Writes `text` to `stream`, ignoring a closed pipe such as `| head`.
pub(crate) fn emit(stream: &mut dyn Write, text: &str) {
    let _ = stream.write_all(text.as_bytes());
}
