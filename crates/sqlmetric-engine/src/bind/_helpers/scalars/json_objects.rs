//! `json_build_object`: a `json` object of alternating keys and values, written as PostgreSQL 17's `json_build_object` writes it.

use std::fmt::Write as _;
use std::sync::Arc;

use crate::bind::_helpers::scalars::expressions::plain;
use crate::bind::models::{Binder, Bound, Expr, External, Unbound};
use crate::constants::{
    FIRST_PRINTABLE, INTERNAL_ERROR, JSON_BUILD_OBJECT, NULL_VALUE_NOT_ALLOWED,
};
use crate::errors::EngineError;
use crate::execute::types::CatalogFunction;
use crate::values::main::numeric_text::numeric_text;
use crate::values::main::value_text::value_text;
use crate::values::models::{PgType, Session, SqlType, Value};

impl Binder<'_> {
    /// `json_build_object(args)`: its arguments, an untyped literal read as `text`, as alternating keys and values. An odd count is `Unsupported`: PostgreSQL raises 22023 only when the call runs. A key or value of a type whose JSON form the engine does not write, a float or a date or time among them, whose text depends on the session, is `Unsupported`, as is a key that is `json`, which PostgreSQL refuses as no scalar.
    pub(crate) fn json_object(&mut self, args: Vec<Bound>) -> Result<Bound, Unbound> {
        if !args.len().is_multiple_of(2) {
            return Err(Unbound::Unsupported);
        }
        let args: Vec<Bound> = args
            .into_iter()
            .map(|arg| match (&arg.expr, arg.sql_type.pg_type) {
                (Expr::Parameter(_), PgType::Unknown) => Err(Unbound::Unsupported),
                (_, PgType::Unknown) => self.cast_to(arg, plain(PgType::Text)),
                _ => Ok(arg),
            })
            .collect::<Result<_, _>>()?;
        let written = |pg_type: PgType, key: bool| {
            json_form(pg_type).is_some_and(|form| !(key && form == JsonForm::Raw))
        };
        if !args
            .iter()
            .enumerate()
            .all(|(index, arg)| written(arg.sql_type.pg_type, index % 2 == 0))
        {
            return Err(Unbound::Unsupported);
        }
        let nullable_keys: bool = args.iter().step_by(2).any(
            |key| !matches!(&key.expr, Expr::Constant(value) if !matches!(value, Value::Null)),
        );
        let function: JsonObject = JsonObject {
            takes: args.iter().map(|arg| arg.sql_type).collect(),
            nullable_keys,
            session: self.session,
        };
        Ok(Bound {
            expr: Expr::External(External(Arc::new(function)), args),
            sql_type: plain(PgType::Json),
        })
    }
}

/// How `datum_to_json` writes a value of a type: as a JSON literal, as a number unless its text is none, as a string, or as the JSON it is.
#[derive(Clone, Copy, Debug, PartialEq)]
enum JsonForm {
    Literal,
    Number,
    String,
    Raw,
}

/// How a value of `pg_type` is written in JSON, none for a type the engine does not write.
fn json_form(pg_type: PgType) -> Option<JsonForm> {
    Some(match pg_type {
        PgType::Bool => JsonForm::Literal,
        PgType::Int2 | PgType::Int4 | PgType::Int8 | PgType::Numeric => JsonForm::Number,
        PgType::Text
        | PgType::Varchar
        | PgType::Bpchar
        | PgType::Name
        | PgType::Char
        | PgType::Oid => JsonForm::String,
        PgType::Json => JsonForm::Raw,
        _ => return None,
    })
}

/// `json_build_object` over arguments of the types it `takes`: each key written as a JSON string and each value in its JSON form, NULL as `null`, joined as PostgreSQL writes them, `{"k" : v, ...}`. A NULL key is refused with 22004 as the call meets it, which can happen only when `nullable_keys`.
#[derive(Debug)]
struct JsonObject {
    takes: Vec<SqlType>,
    nullable_keys: bool,
    /// The session its `"char"` values are written in, as `charout` writes them.
    session: Session,
}

impl CatalogFunction for JsonObject {
    fn name(&self) -> String {
        JSON_BUILD_OBJECT.to_owned()
    }

    fn takes(&self) -> Vec<SqlType> {
        self.takes.clone()
    }

    fn result(&self) -> SqlType {
        plain(PgType::Json)
    }

    fn strict(&self) -> bool {
        false
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        let mut object: String = String::from("{");
        for (index, (pair, types)) in args.chunks(2).zip(self.takes.chunks(2)).enumerate() {
            let ([key, value], [_, value_type]) = (pair, types) else {
                return Err(EngineError::new(
                    INTERNAL_ERROR,
                    "json_build_object lost an argument",
                ));
            };
            if index > 0 {
                object.push_str(", ");
            }
            let key: String = match json_text(key, false, &self.session) {
                None => {
                    return Err(EngineError::new(
                        NULL_VALUE_NOT_ALLOWED,
                        "null value not allowed for object key",
                    ));
                }
                Some((_, text)) => text,
            };
            object.push_str(&json_string(&key));
            object.push_str(" : ");
            match json_text(value, value_type.pg_type == PgType::Json, &self.session) {
                None => object.push_str("null"),
                Some((true, text)) => object.push_str(&text),
                Some((false, text)) => object.push_str(&json_string(&text)),
            }
        }
        object.push('}');
        Ok(Value::Text(object))
    }

    fn can_fail(&self) -> bool {
        self.nullable_keys
    }
}

/// `value`'s JSON text in `session`, none for NULL: whether it is written as it is, a literal, a number or, when `json`, JSON, and the text; a `numeric` that is no JSON number, as `NaN` or `Infinity`, is written as a string.
fn json_text(value: &Value, json: bool, session: &Session) -> Option<(bool, String)> {
    Some(match value {
        Value::Null => return None,
        Value::Bool(value) => (true, value.to_string()),
        Value::Int2(value) => (true, value.to_string()),
        Value::Int4(value) => (true, value.to_string()),
        Value::Int8(value) => (true, value.to_string()),
        Value::Numeric(value) => {
            let text: String = numeric_text(value);
            let number: bool = text
                .starts_with(|first: char| first.is_ascii_digit() || first == '-')
                && text.ends_with(|last: char| last.is_ascii_digit());
            (number, text)
        }
        Value::Oid(value) => (false, value.to_string()),
        Value::Char(_) => (false, value_text(value, session)?),
        Value::Text(text) => (json, text.clone()),
        _ => return None,
    })
}

/// `text` as a JSON string, as PostgreSQL's `escape_json` writes it: quoted, with `"`, `\` and the control characters below `FIRST_PRINTABLE` escaped, the ones without a short escape as `\u00xx`.
fn json_string(text: &str) -> String {
    let mut json: String = String::from("\"");
    for character in text.chars() {
        match character {
            '"' => json.push_str("\\\""),
            '\\' => json.push_str("\\\\"),
            '\u{8}' => json.push_str("\\b"),
            '\u{c}' => json.push_str("\\f"),
            '\n' => json.push_str("\\n"),
            '\r' => json.push_str("\\r"),
            '\t' => json.push_str("\\t"),
            control if u32::from(control) < FIRST_PRINTABLE => {
                let _ = write!(json, "\\u{:04x}", u32::from(control));
            }
            other => json.push(other),
        }
    }
    json.push('"');
    json
}
