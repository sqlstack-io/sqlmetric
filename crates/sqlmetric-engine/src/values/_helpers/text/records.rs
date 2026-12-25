//! A `record` written as PostgreSQL 17's `record_out` writes it.

/// A record of `fields`, each its text or none for NULL, as `record_out` writes it: in parentheses, separated by commas, NULL as nothing, and a field quoted with `"`, its `"` and `\` doubled, when it is empty or holds a quote, backslash, parenthesis, comma or white space.
pub(crate) fn record_text(fields: &[Option<String>]) -> String {
    let written: Vec<String> = fields
        .iter()
        .map(|field| match field {
            None => String::new(),
            Some(text) => quoted_field(text),
        })
        .collect();
    format!("({})", written.join(","))
}

/// A field's `text` as `record_out` writes it, quoted when it must be.
fn quoted_field(text: &str) -> String {
    let quoted: bool = text.is_empty()
        || text
            .chars()
            .any(|c| matches!(c, '"' | '\\' | '(' | ')' | ',') || c.is_ascii_whitespace());
    if !quoted {
        return text.to_owned();
    }
    let mut written: String = String::from('"');
    for c in text.chars() {
        if matches!(c, '"' | '\\') {
            written.push(c);
        }
        written.push(c);
    }
    written.push('"');
    written
}
