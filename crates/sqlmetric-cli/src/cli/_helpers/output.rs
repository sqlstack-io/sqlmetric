//! Writing results.

use std::io::Write;

/// Writes `text` to `stream`, ignoring a closed pipe such as `| head`.
pub(crate) fn emit(stream: &mut dyn Write, text: &str) {
    let _ = stream.write_all(text.as_bytes());
}
