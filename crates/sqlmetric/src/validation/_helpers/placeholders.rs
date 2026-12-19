//! The querying user's attributes in row policy filters.

/// `filter` with each `{{ user.<attribute> }}` placeholder read as `NULL`, so it parses as SQL.
pub(crate) fn without_user_placeholders(filter: &str) -> String {
    let mut text = String::with_capacity(filter.len());
    let mut rest = filter;
    while let Some(start) = rest.find("{{") {
        let Some(length) = rest[start..].find("}}") else {
            break;
        };
        let inside = rest[start + 2..start + length].trim();
        text.push_str(&rest[..start]);
        if inside.starts_with("user.") {
            text.push_str("NULL");
        } else {
            text.push_str(&rest[start..start + length + 2]);
        }
        rest = &rest[start + length + 2..];
    }
    text.push_str(rest);
    text
}
