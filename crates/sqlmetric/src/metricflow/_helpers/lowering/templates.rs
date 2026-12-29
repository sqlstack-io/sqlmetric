//! MetricFlow's template calls, such as `{{ Dimension('order__status') }}`, as dimension references.

use crate::ir::models::OrderKey;
use crate::metricflow::constants::{DESCENDING_METHOD, METRIC_CALL, PYTHON_FALSE, PYTHON_TRUE};
use crate::metricflow::models::{TemplateArgument, TemplateCall, TemplateValue};

/// What is left of a template call's text after one part of it is read.
type Parsed<'text, T> = Result<(T, &'text str), String>;

/// `sql` with each `{{ ... }}` call replaced by the dimension, time dimension or entity reference it names.
pub(crate) fn translate_filter(sql: &str) -> Result<String, String> {
    let mut translated: String = String::new();
    let mut rest: &str = sql;
    while let Some((before, after)) = rest.split_once("{{") {
        let Some((call, remainder)) = after.split_once("}}") else {
            return Err(format!("\"{}\" opens {{{{ without closing it", sql.trim()));
        };
        translated.push_str(before);
        translated.push_str(&translate_call(call.trim())?);
        rest = remainder;
    }
    translated.push_str(rest);
    Ok(translated.trim().to_owned())
}

/// The reference a call such as `TimeDimension('metric_time', 'day')` names, such as `metric_time__day`.
pub(crate) fn translate_call(text: &str) -> Result<String, String> {
    let call: TemplateCall = parse_call(text)?;
    let name: &str =
        text_argument(&call.arguments, 0, "name").ok_or_else(|| format!("{text} names nothing"))?;
    if call.name == METRIC_CALL {
        return match list_argument(&call.arguments, 1, "group_by").as_slice() {
            [entity] if call.methods.is_empty() => Ok(format!("{entity}__{name}")),
            _ => Err(format!(
                "{text} filters by a metric grouped by other than one entity, which is not supported yet"
            )),
        };
    }
    let entity_path_position: usize = match call.name.as_str() {
        "TimeDimension" => 2,
        _ => 1,
    };
    let mut parts: Vec<String> =
        list_argument(&call.arguments, entity_path_position, "entity_path");
    parts.push(name.to_owned());
    if let Some(part) = chosen_argument(&call.arguments, 4, "date_part_name") {
        let TemplateValue::Text(part) = part else {
            return Err(format!(
                "{text} names its date part with something other than text"
            ));
        };
        let part: &str = match part.to_ascii_lowercase().as_str() {
            "dow" => "isodow",
            "year" => "year",
            "quarter" => "quarter",
            "month" => "month",
            "day" => "day",
            "doy" => "doy",
            _ => {
                return Err(format!(
                    "{text} reads date part \"{part}\", which MetricFlow does not define"
                ));
            }
        };
        let reference: String = parts.join("__");
        let read: String = match reference.rsplit_once("__").map(|(_, grain)| grain) {
            Some(
                "day" | "hour" | "minute" | "second" | "millisecond" | "microsecond" | "nanosecond",
            ) => reference,
            Some("week" | "month" | "quarter" | "year") => {
                return Err(format!(
                    "{text} reads a date part of a time coarser than a day, which is not supported yet"
                ));
            }
            _ => format!("{reference}__day"),
        };
        return Ok(format!("EXTRACT({part} FROM {read})"));
    }
    let mut grain: Option<String> = match call.name.as_str() {
        "Dimension" | "Entity" => None,
        "TimeDimension" => {
            text_argument(&call.arguments, 1, "time_granularity_name").map(str::to_owned)
        }
        other => {
            return Err(format!(
                "{text} calls {other}, which is not a MetricFlow filter call"
            ));
        }
    };
    for (method, arguments) in &call.methods {
        match method.as_str() {
            "grain" => grain = text_argument(arguments, 0, "time_granularity").map(str::to_owned),
            "descending" => {}
            other => {
                return Err(format!(
                    "{text} uses .{other}(), which is not supported yet"
                ));
            }
        }
    }
    let grain: Option<String> = grain
        .map(|grain| grain.to_ascii_lowercase())
        .filter(|grain| !name.ends_with(&format!("__{grain}")));
    parts.extend(grain);
    Ok(parts.join("__"))
}

/// The key a saved query's `order_by` item, such as `Metric('revenue').descending(True)` or `TimeDimension('metric_time', 'month')`, orders by.
pub(crate) fn translate_order(text: &str) -> Result<OrderKey, String> {
    let call: TemplateCall = parse_call(text)?;
    let mut descending: bool = false;
    for (method, arguments) in &call.methods {
        if method == DESCENDING_METHOD {
            descending = text_argument(arguments, 0, DESCENDING_METHOD) != Some(PYTHON_FALSE);
        }
    }
    if call.name != METRIC_CALL {
        let name: String = translate_call(text)?;
        return Ok(OrderKey { name, descending });
    }
    match text_argument(&call.arguments, 0, "name") {
        Some(name) if list_argument(&call.arguments, 1, "group_by").is_empty() => Ok(OrderKey {
            name: name.to_owned(),
            descending,
        }),
        _ => Err(format!(
            "{text} orders by a metric grouped by an entity, which is not supported yet"
        )),
    }
}

fn text_argument<'call>(
    arguments: &'call [TemplateArgument],
    position: usize,
    keyword: &str,
) -> Option<&'call str> {
    match chosen_argument(arguments, position, keyword) {
        Some(TemplateValue::Text(text)) => Some(text),
        _ => None,
    }
}

fn list_argument(arguments: &[TemplateArgument], position: usize, keyword: &str) -> Vec<String> {
    match chosen_argument(arguments, position, keyword) {
        Some(TemplateValue::List(entities)) => entities.clone(),
        _ => Vec::new(),
    }
}

/// The argument passed as `keyword`, or else the one at `position` among the positional arguments.
fn chosen_argument<'call>(
    arguments: &'call [TemplateArgument],
    position: usize,
    keyword: &str,
) -> Option<&'call TemplateValue> {
    let by_keyword = arguments
        .iter()
        .find(|argument| argument.keyword.as_deref() == Some(keyword));
    let by_position = arguments
        .iter()
        .filter(|argument| argument.keyword.is_none())
        .nth(position);
    by_keyword.or(by_position).map(|argument| &argument.value)
}

/// `Name(arguments).method(arguments)...`, with string and string-list arguments.
fn parse_call(text: &str) -> Result<TemplateCall, String> {
    let malformed = || format!("\"{text}\" is not a MetricFlow template call");
    let (name, mut rest) = identifier(text);
    let arguments: Vec<TemplateArgument>;
    (arguments, rest) = argument_list(rest).map_err(|_| malformed())?;
    let mut methods: Vec<(String, Vec<TemplateArgument>)> = Vec::new();
    while let Some(after_dot) = rest.trim_start().strip_prefix('.') {
        let (method, after_name) = identifier(after_dot);
        let (method_arguments, after_arguments) =
            argument_list(after_name).map_err(|_| malformed())?;
        methods.push((method, method_arguments));
        rest = after_arguments;
    }
    match (name.is_empty(), rest.trim().is_empty()) {
        (false, true) => Ok(TemplateCall {
            name,
            arguments,
            methods,
        }),
        _ => Err(malformed()),
    }
}

/// `(argument, keyword=argument, ...)` at the start of `text`.
fn argument_list(text: &str) -> Parsed<'_, Vec<TemplateArgument>> {
    let mut rest: &str = text
        .trim_start()
        .strip_prefix('(')
        .ok_or_else(|| "expected (".to_owned())?;
    let mut arguments: Vec<TemplateArgument> = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(')') {
            return Ok((arguments, after));
        }
        let (keyword, after_keyword) = keyword(rest);
        let (value, after_value) = value(after_keyword.trim_start())?;
        arguments.push(TemplateArgument { keyword, value });
        rest = after_value.trim_start();
        rest = match rest.strip_prefix(',') {
            Some(after_comma) => after_comma,
            None if rest.starts_with(')') => rest,
            None => return Err("expected , or )".to_owned()),
        };
    }
}

/// The `keyword=` at the start of `text`, if there is one.
fn keyword(text: &str) -> (Option<String>, &str) {
    let (word, after_word) = identifier(text);
    match after_word.trim_start().strip_prefix('=') {
        Some(after_equals) if !word.is_empty() => (Some(word), after_equals),
        _ => (None, text),
    }
}

/// A string, a list of strings, or Python's `True` or `False`, at the start of `text`.
fn value(text: &str) -> Parsed<'_, TemplateValue> {
    let (word, after_word) = identifier(text);
    if word == PYTHON_TRUE || word == PYTHON_FALSE {
        return Ok((TemplateValue::Text(word), after_word));
    }
    let Some(mut rest) = text.strip_prefix('[') else {
        return string(text).map(|(value, rest)| (TemplateValue::Text(value), rest));
    };
    let mut items: Vec<String> = Vec::new();
    loop {
        rest = rest.trim_start();
        if let Some(after) = rest.strip_prefix(']') {
            return Ok((TemplateValue::List(items), after));
        }
        let (item, after_item) = string(rest)?;
        items.push(item);
        rest = after_item.trim_start();
        rest = rest.strip_prefix(',').unwrap_or(rest);
    }
}

/// A single- or double-quoted string at the start of `text`.
fn string(text: &str) -> Parsed<'_, String> {
    let quote: char = text
        .chars()
        .next()
        .filter(|first| *first == '\'' || *first == '"')
        .ok_or_else(|| "expected a string".to_owned())?;
    let inner: &str = &text[quote.len_utf8()..];
    let (value, rest) = inner
        .split_once(quote)
        .ok_or_else(|| "a string is left unclosed".to_owned())?;
    Ok((value.to_owned(), rest))
}

/// The identifier at the start of `text`, after any spaces, and what follows it.
fn identifier(text: &str) -> (String, &str) {
    let text: &str = text.trim_start();
    let end: usize = text
        .char_indices()
        .find(|(_, character)| !(character.is_alphanumeric() || *character == '_'))
        .map_or(text.len(), |(index, _)| index);
    (text[..end].to_owned(), &text[end..])
}
