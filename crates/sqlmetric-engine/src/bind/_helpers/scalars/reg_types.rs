//! The reg types `regproc`, `regprocedure`, `regclass`, `regtype` and `regnamespace`: an object's oid, read from its name and written as its name, as PostgreSQL 17's `regprocin`, `regclassin`, `regtypein`, `regnamespacein` and their output functions read and write it, `regprocedure` read only from its oid, over the objects `Relations::objects` finds.

use std::sync::Arc;

use sqlbabel_syntax::expressions::tree::models::Expression;
use sqlbabel_syntax::expressions::types::models::DataType;

use crate::bind::_helpers::scalars::column_names::typname;
use crate::bind::_helpers::scalars::expressions::sql_type;
use crate::bind::models::{Binder, Bound, Expr, External, Unbound};
use crate::constants::{
    AMBIGUOUS_FUNCTION, CANNOT_COERCE, FEATURE_NOT_SUPPORTED, INFORMATION_SCHEMA, INVALID_NAME,
    INVALID_SCHEMA_NAME, MAX_TIME_PRECISION, NAME_BYTES, NO_OBJECT, PG_CATALOG, SYNTAX_ERROR,
    TIMETZ, TYPE_NAME_TEMPLATE, UNDEFINED_FUNCTION, UNDEFINED_OBJECT, UNDEFINED_TABLE,
};
use crate::errors::EngineError;
use crate::execute::types::{CatalogFunction, CatalogObjects, ObjectKind};
use crate::values::main::type_facts::type_facts;
use crate::values::main::typed_from_text::typed_from_text;
use crate::values::models::{
    ArrayValue, CatalogType, CatalogValue, PgType, Session, SqlType, Value,
};

/// The kind of object `pg_type` names when it is a reg type the engine reads.
pub(crate) fn reg_kind(pg_type: PgType) -> Option<ObjectKind> {
    match pg_type {
        PgType::Catalog(CatalogType::RegProc) => Some(ObjectKind::Function),
        PgType::Catalog(CatalogType::RegProcedure) => Some(ObjectKind::Procedure),
        PgType::Catalog(CatalogType::RegClass) => Some(ObjectKind::Relation),
        PgType::Catalog(CatalogType::RegType) => Some(ObjectKind::Type),
        PgType::Catalog(CatalogType::RegNamespace) => Some(ObjectKind::Namespace),
        _ => None,
    }
}

/// The reg type naming objects of `kind`.
fn reg_type(kind: ObjectKind) -> SqlType {
    SqlType {
        pg_type: PgType::Catalog(match kind {
            ObjectKind::Function => CatalogType::RegProc,
            ObjectKind::Procedure => CatalogType::RegProcedure,
            ObjectKind::Relation => CatalogType::RegClass,
            ObjectKind::Type => CatalogType::RegType,
            ObjectKind::Namespace => CatalogType::RegNamespace,
        }),
        typmod: -1,
        domain: None,
    }
}

/// The value of the reg type of `kind` holding `oid`: written `-` for oid 0, as the object `objects` writes it, or as the number when there is none, as PostgreSQL's output functions write an oid no object has.
pub(crate) fn reg_value(objects: &dyn CatalogObjects, oid: u32) -> Value {
    let text: String = match oid {
        0 => NO_OBJECT.to_owned(),
        _ => objects.text(oid).unwrap_or_else(|| oid.to_string()),
    };
    Value::Catalog(Box::new(CatalogValue {
        text,
        binary: Some(oid.to_be_bytes().to_vec()),
    }))
}

/// Text read as a reg type of `kind`, as its input function reads it in `session`, or as `to_regclass` and its kin read it when `missing_ok`, answering NULL for a name no object has and for a name they cannot read.
#[derive(Debug)]
pub(crate) struct RegInput {
    pub(crate) kind: ObjectKind,
    pub(crate) objects: Arc<dyn CatalogObjects>,
    pub(crate) missing_ok: bool,
    pub(crate) session: Session,
}

impl RegInput {
    /// `text` read as the reg type: its value, NULL for an object `reg_input` does not find; `Err(None)` for a name the engine does not read.
    fn read(&self, text: &str) -> Result<Value, Option<EngineError>> {
        Ok(match reg_input(self, text)? {
            Some(oid) => reg_value(&*self.objects, oid),
            None => Value::Null,
        })
    }
}

impl CatalogFunction for RegInput {
    fn name(&self) -> String {
        let name: &str = match (self.kind, self.missing_ok) {
            (ObjectKind::Function, false) => "regprocin",
            (ObjectKind::Function, true) => "to_regproc",
            (ObjectKind::Procedure, false) => "regprocedurein",
            (ObjectKind::Procedure, true) => "to_regprocedure",
            (ObjectKind::Relation, false) => "regclassin",
            (ObjectKind::Relation, true) => "to_regclass",
            (ObjectKind::Type, false) => "regtypein",
            (ObjectKind::Type, true) => "to_regtype",
            (ObjectKind::Namespace, false) => "regnamespacein",
            (ObjectKind::Namespace, true) => "to_regnamespace",
        };
        name.to_owned()
    }

    fn takes(&self) -> Vec<SqlType> {
        vec![SqlType {
            pg_type: PgType::Text,
            typmod: -1,
            domain: None,
        }]
    }

    fn result(&self) -> SqlType {
        reg_type(self.kind)
    }

    fn strict(&self) -> bool {
        true
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        match args {
            [Value::Text(text)] => self.read(text).map_err(|failure| {
                failure.unwrap_or_else(|| {
                    EngineError::new(
                        FEATURE_NOT_SUPPORTED,
                        format!("the engine does not read the name \"{text}\""),
                    )
                })
            }),
            _ => Ok(Value::Null),
        }
    }
}

/// An oid read as the reg type of `kind`, as the binary-coercible casts from `oid` and the integers read it.
#[derive(Debug)]
pub(crate) struct RegOutput {
    pub(crate) kind: ObjectKind,
    pub(crate) objects: Arc<dyn CatalogObjects>,
}

impl CatalogFunction for RegOutput {
    fn name(&self) -> String {
        typname(reg_type(self.kind).pg_type).to_owned()
    }

    fn takes(&self) -> Vec<SqlType> {
        vec![SqlType {
            pg_type: PgType::Oid,
            typmod: -1,
            domain: None,
        }]
    }

    fn result(&self) -> SqlType {
        reg_type(self.kind)
    }

    fn strict(&self) -> bool {
        true
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        Ok(match args {
            [Value::Oid(oid)] => reg_value(&*self.objects, *oid),
            _ => Value::Null,
        })
    }
}

/// The oid `text` names as an object of `input`'s kind, as its input function reads it: `-` is oid 0 and digits alone are an oid, read as `oidin` reads them; else a name, a function's or a relation's optionally qualified by its schema, a type's as PostgreSQL's grammar reads a type name, a schema's alone, a function's refused when several functions share it. None when no object has the name and `input` is `missing_ok`; refused as PostgreSQL refuses it otherwise, or when the name cannot be read, which `missing_ok` answers NULL for, though not a relation name of too many parts or a type name PostgreSQL's grammar refuses. `Err(None)` for a name the engine does not read: a function's or a relation's qualified by a database, a type's the engine does not parse, or a `regprocedure`'s, which names the function's argument types.
fn reg_input(input: &RegInput, text: &str) -> Result<Option<u32>, Option<EngineError>> {
    let (kind, objects, missing_ok): (ObjectKind, &dyn CatalogObjects, bool) =
        (input.kind, &*input.objects, input.missing_ok);
    if text == NO_OBJECT {
        return Ok(Some(0));
    }
    if !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()) {
        return match typed_from_text(text, PgType::Oid, &input.session)? {
            Value::Oid(oid) => Ok(Some(oid)),
            _ => Err(None),
        };
    }
    let unreadable = || match missing_ok {
        true => Ok(None),
        false => Err(Some(EngineError::new(INVALID_NAME, "invalid name syntax"))),
    };
    let (found, name): (Option<u32>, String) = match kind {
        ObjectKind::Procedure => return Err(None),
        ObjectKind::Function => return function_oid(input, text),
        ObjectKind::Type => match type_oid(objects, text) {
            Ok(found) => found,
            Err(TypeName::Unread) if missing_ok && text.trim().is_empty() => return Ok(None),
            Err(TypeName::Unread) => return Err(None),
            Err(TypeName::Refused(failure)) => return Err(Some(failure)),
        },
        _ => {
            let Some(names) = split_identifiers(text) else {
                return unreadable();
            };
            let found: Option<u32> = match (kind, names.as_slice()) {
                (_, [name]) => only(objects.oids(None, name)),
                (ObjectKind::Namespace, _) => return unreadable(),
                (_, [schema, name]) => only(objects.oids(Some(schema), name)),
                (_, [_, _, _]) => return Err(None),
                _ => {
                    return Err(Some(EngineError::new(
                        SYNTAX_ERROR,
                        format!(
                            "improper relation name (too many dotted names): {}",
                            names.join(".")
                        ),
                    )));
                }
            };
            (found, names.join("."))
        }
    };
    match (found, missing_ok) {
        (Some(oid), _) => Ok(Some(oid)),
        (None, true) => Ok(None),
        (None, false) => Err(Some(missing(kind, &name))),
    }
}

/// The oid of the function `text` names, as `regprocin` reads it after `-` and an oid: a name optionally qualified by its schema, refused with 42883 when no function has it and 42725 when several do, each error naming `text` as written; NULL for both when `input` is `missing_ok`. `Err(None)` for a name qualified by a database.
fn function_oid(input: &RegInput, text: &str) -> Result<Option<u32>, Option<EngineError>> {
    let oids: Vec<u32> = match split_identifiers(text).as_deref() {
        Some([name]) => input.objects.oids(None, name),
        Some([schema, name]) => input.objects.oids(Some(schema), name),
        Some([_, _, _]) => return Err(None),
        Some(names) => {
            return Err(Some(EngineError::new(
                SYNTAX_ERROR,
                format!(
                    "improper qualified name (too many dotted names): {}",
                    names.join(".")
                ),
            )));
        }
        None if input.missing_ok => return Ok(None),
        None => {
            return Err(Some(EngineError::new(INVALID_NAME, "invalid name syntax")));
        }
    };
    match (oids.as_slice(), input.missing_ok) {
        ([oid], _) => Ok(Some(*oid)),
        (_, true) => Ok(None),
        ([], false) => Err(Some(EngineError::new(
            UNDEFINED_FUNCTION,
            format!("function \"{text}\" does not exist"),
        ))),
        (_, false) => Err(Some(EngineError::new(
            AMBIGUOUS_FUNCTION,
            format!("more than one function named \"{text}\""),
        ))),
    }
}

/// The one oid of `oids`, none when they are none; a relation's, type's or schema's name names one object at most.
fn only(oids: Vec<u32>) -> Option<u32> {
    oids.first().copied()
}

/// PostgreSQL's refusal of `name`, which no object of `kind` has.
fn missing(kind: ObjectKind, name: &str) -> EngineError {
    let (code, noun): (&str, &str) = match kind {
        ObjectKind::Function | ObjectKind::Procedure => (UNDEFINED_FUNCTION, "function"),
        ObjectKind::Relation => (UNDEFINED_TABLE, "relation"),
        ObjectKind::Type => (UNDEFINED_OBJECT, "type"),
        ObjectKind::Namespace => (INVALID_SCHEMA_NAME, "schema"),
    };
    EngineError::new(code, format!("{noun} \"{name}\" does not exist"))
}

/// Why a type name reads as no oid: a name the engine does not read, or one PostgreSQL refuses.
enum TypeName {
    Unread,
    Refused(EngineError),
}

/// The oid of the type `text` names, as PostgreSQL's `parseTypeString` reads it, with the name PostgreSQL's refusal writes: the type of `SELECT NULL::text` when that statement is nothing else; a type the engine computes by its own oid, an array of one by its array type, found by its `_` name, and any other name as `objects` finds it, its modifier read and dropped. None when no type has the name.
fn type_oid(objects: &dyn CatalogObjects, text: &str) -> Result<(Option<u32>, String), TypeName> {
    let data_type: DataType = cast_type(text).ok_or(TypeName::Unread)?;
    match &data_type {
        DataType::Custom { name } => match split_identifiers(name).as_deref() {
            Some([name]) => Ok((only(objects.oids(None, name)), name.clone())),
            Some([schema, name]) => Ok((
                only(objects.oids(Some(schema), name)),
                format!("{schema}.{name}"),
            )),
            _ => Err(TypeName::Unread),
        },
        DataType::Array {
            element_type,
            dimension: None,
        } if !matches!(
            **element_type,
            DataType::Custom { .. } | DataType::Array { .. }
        ) =>
        {
            let element: &str = match bare_type(element_type)? {
                Some(pg_type) => typname(pg_type),
                None => TIMETZ,
            };
            let array: String = format!("_{element}");
            Ok((only(objects.oids(None, &array)), array))
        }
        DataType::Array { .. } => Err(TypeName::Unread),
        _ => match bare_type(&data_type)? {
            Some(pg_type) => Ok((Some(type_facts(pg_type).oid), typname(pg_type).to_owned())),
            None => Ok((
                only(objects.oids(Some(PG_CATALOG), TIMETZ)),
                TIMETZ.to_owned(),
            )),
        },
    }
}

/// The type `data_type` names, its modifier read and dropped as `parseTypeString` drops it: a `time` or `timestamp` of a precision up to 6, which PostgreSQL reads without a warning; none for `time with time zone`, which the engine does not compute.
fn bare_type(data_type: &DataType) -> Result<Option<PgType>, TypeName> {
    match data_type {
        DataType::Time { precision, .. } | DataType::Timestamp { precision, .. }
            if precision.is_some_and(|precision| precision > MAX_TIME_PRECISION) =>
        {
            Err(TypeName::Unread)
        }
        DataType::Time { timezone: true, .. } => Ok(None),
        DataType::Time { .. } => Ok(Some(PgType::Time)),
        DataType::Timestamp { timezone: true, .. } => Ok(Some(PgType::TimestampTz)),
        DataType::Timestamp { .. } => Ok(Some(PgType::Timestamp)),
        _ => match sql_type(data_type) {
            Ok(sql_type) => Ok(Some(sql_type.pg_type)),
            Err(Unbound::Refused(failure)) => Err(TypeName::Refused(failure)),
            Err(_) => Err(TypeName::Unread),
        },
    }
}

/// The type `SELECT NULL::text` casts to, when SQLBabel's PostgreSQL parser reads that statement as nothing but the cast, as PostgreSQL's `parseTypeString` requires.
fn cast_type(text: &str) -> Option<DataType> {
    let cast = |sql: &str| -> Option<Expression> {
        match sqlbabel_syntax_postgres::parse(sql) {
            Ok(parsed) => match (parsed.gaps.is_empty(), parsed.statements.as_slice()) {
                (true, [statement]) => Some(statement.clone()),
                _ => None,
            },
            Err(_) => None,
        }
    };
    let written: Expression = cast(&format!("SELECT NULL::{text}"))?;
    let mut template: Expression = cast(TYPE_NAME_TEMPLATE)?;
    let data_type: DataType = only_cast(&written)?.to.clone();
    if let Expression::Select(select) = &mut template
        && let [Expression::Cast(cast)] = select.expressions.as_mut_slice()
    {
        cast.to = data_type.clone();
    }
    (template == written).then_some(data_type)
}

/// The one cast `statement` selects, when it is a `SELECT` of one cast.
fn only_cast(
    statement: &Expression,
) -> Option<&sqlbabel_syntax::expressions::operators::models::Cast> {
    match statement {
        Expression::Select(select) => match select.expressions.as_slice() {
            [Expression::Cast(cast)] => Some(cast),
            _ => None,
        },
        _ => None,
    }
}

/// The names of `text`, a dotted list of identifiers, as PostgreSQL's `SplitIdentifierString` reads it: white space around each name, a double-quoted name kept as written with `""` read as `"`, an unquoted one folded to lower case in ASCII, each cut to the bytes an identifier holds. None for an empty list, an empty name, an unterminated quote, or anything else between names.
pub(crate) fn split_identifiers(text: &str) -> Option<Vec<String>> {
    let space = |c: &char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}');
    let mut chars = text.chars().peekable();
    let mut names: Vec<String> = Vec::new();
    while chars.next_if(space).is_some() {}
    chars.peek()?;
    loop {
        let mut name: String = String::new();
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next()? {
                    '"' if chars.next_if_eq(&'"').is_some() => name.push('"'),
                    '"' => break,
                    c => name.push(c),
                }
            }
            if name.is_empty() {
                return None;
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != '.' && !space(c)) {
                name.push(c.to_ascii_lowercase());
            }
            if name.is_empty() {
                return None;
            }
        }
        while name.len() > NAME_BYTES {
            name.pop();
        }
        names.push(name);
        while chars.next_if(space).is_some() {}
        match chars.next() {
            None => return Some(names),
            Some('.') => while chars.next_if(space).is_some() {},
            Some(_) => return None,
        }
    }
}

impl Binder<'_> {
    /// The type a cast names, as `sql_type` reads it; a name the engine does not read, without a modifier, that no type of the catalog has, in `pg_catalog`, or unqualified in `pg_catalog`, `public` or `information_schema` and named by no relation, whose row type it would be, refused with 42704 as PostgreSQL's `typenameType` refuses it. A name the search path may find elsewhere is `Unsupported`.
    pub(crate) fn cast_target(&self, data_type: &DataType) -> Result<SqlType, Unbound> {
        let unread: Unbound = match sql_type(data_type) {
            Err(Unbound::Unsupported) => Unbound::Unsupported,
            answer => return answer,
        };
        let DataType::Custom { name } = data_type else {
            return Err(unread);
        };
        if name.contains('(') {
            return Err(unread);
        }
        let (schema, name, written): (Option<&str>, String, String) =
            match split_identifiers(name).as_deref() {
                Some([name]) => (None, name.clone(), name.clone()),
                Some([schema, name]) if schema == PG_CATALOG => {
                    (Some(PG_CATALOG), name.clone(), format!("{schema}.{name}"))
                }
                _ => return Err(unread),
            };
        let Some(objects) = self.relations.objects(ObjectKind::Type) else {
            return Err(unread);
        };
        let found: bool = match schema {
            Some(schema) => !objects.oids(Some(schema), &name).is_empty(),
            None => {
                !objects.oids(None, &name).is_empty()
                    || !objects.oids(Some(INFORMATION_SCHEMA), &name).is_empty()
                    || self.relations.relation(None, &name).is_some()
                    || self.relations.view(None, &name).is_some()
            }
        };
        match found {
            true => Err(unread),
            false => Err(Unbound::Refused(missing(ObjectKind::Type, &written))),
        }
    }

    /// `input` cast to the reg type of `kind`: an untyped literal read now, as PostgreSQL's parser reads it, text, `character varying`, `name` and `character` read on each row as a relation's or a schema's name, raising as `regclassin` raises, as PostgreSQL's casts and its input and output conversion read them, and `oid`, the integers and a `regproc` or `regprocedure` cast to the other taken as the oid, as PostgreSQL's binary-coercible casts take them. Refused with 42846 from any other type, which PostgreSQL has no cast from; `Unsupported` for a type name read on each row, or when the engine does not hold the catalog's objects of `kind`.
    pub(crate) fn reg_cast(&mut self, input: Bound, kind: ObjectKind) -> Result<Bound, Unbound> {
        let objects: Arc<dyn CatalogObjects> =
            self.relations.objects(kind).ok_or(Unbound::Unsupported)?;
        let function = RegInput {
            kind,
            objects: Arc::clone(&objects),
            missing_ok: false,
            session: self.session,
        };
        match (&input.expr, input.sql_type.pg_type) {
            (Expr::Constant(Value::Text(text)), PgType::Unknown) => Ok(Bound {
                expr: Expr::Constant(function.read(text).map_err(read_failure)?),
                sql_type: reg_type(kind),
            }),
            (Expr::Constant(Value::Null), PgType::Unknown) => Ok(Bound {
                expr: Expr::Constant(Value::Null),
                sql_type: reg_type(kind),
            }),
            (_, PgType::Text | PgType::Varchar | PgType::Name | PgType::Bpchar)
                if kind != ObjectKind::Type =>
            {
                let text: Bound = self.cast_to(input, function.takes()[0])?;
                Ok(Bound {
                    sql_type: function.result(),
                    expr: Expr::External(External(Arc::new(function)), vec![text]),
                })
            }
            (_, PgType::Oid | PgType::Int2 | PgType::Int4 | PgType::Int8)
            | (_, PgType::Catalog(CatalogType::RegProc | CatalogType::RegProcedure))
                if !matches!(input.sql_type.pg_type, PgType::Catalog(_))
                    || matches!(kind, ObjectKind::Function | ObjectKind::Procedure) =>
            {
                let function = RegOutput { kind, objects };
                let oid: Bound = self.cast_to(input, function.takes()[0])?;
                Ok(Bound {
                    sql_type: function.result(),
                    expr: Expr::External(External(Arc::new(function)), vec![oid]),
                })
            }
            (
                _,
                PgType::Text | PgType::Varchar | PgType::Name | PgType::Bpchar | PgType::Unknown,
            ) => Err(Unbound::Unsupported),
            (_, from) => Err(Unbound::Refused(EngineError::new(
                CANNOT_COERCE,
                format!(
                    "cannot cast type {} to {}",
                    type_facts(from).name,
                    type_facts(reg_type(kind).pg_type).name
                ),
            ))),
        }
    }

    /// The untyped literal `text` read as an array of the reg type of `kind`, each element read as `reg_cast` reads a literal, when the statement is bound; `Unsupported` when the engine does not hold the catalog's objects of `kind` or does not read an element.
    pub(crate) fn reg_array(&mut self, text: &str, kind: ObjectKind) -> Result<Bound, Unbound> {
        let function = RegInput {
            kind,
            objects: self.relations.objects(kind).ok_or(Unbound::Unsupported)?,
            missing_ok: false,
            session: self.session,
        };
        let value: Value =
            ArrayValue::read_with(text, &|item| function.read(item)).map_err(read_failure)?;
        Ok(Bound {
            expr: Expr::Constant(value),
            sql_type: SqlType {
                pg_type: reg_type(kind)
                    .pg_type
                    .array_type()
                    .ok_or(Unbound::Unsupported)?,
                typmod: -1,
                domain: None,
            },
        })
    }

    /// `to_regclass(name)`, `to_regtype(name)` or `to_regnamespace(name)`: the object `name` names, NULL for a name no object has. A constant type name is read when the call is bound, so a name the engine does not read is refused there; any other argument, such as a parameter, is read on each call, refusing such a name with 0A000.
    pub(crate) fn reg_lookup(
        &mut self,
        kind: ObjectKind,
        args: Vec<Bound>,
    ) -> Result<Bound, Unbound> {
        let objects: Arc<dyn CatalogObjects> =
            self.relations.objects(kind).ok_or(Unbound::Unsupported)?;
        let function = RegInput {
            kind,
            objects,
            missing_ok: true,
            session: self.session,
        };
        let [arg] = <[Bound; 1]>::try_from(args).map_err(|_| Unbound::Unsupported)?;
        let text: Bound = self.coerced(arg, function.takes()[0])?;
        if kind == ObjectKind::Type {
            let value: Option<Value> = match &text.expr {
                Expr::Constant(Value::Text(name)) => {
                    Some(function.read(name).map_err(read_failure)?)
                }
                Expr::Constant(Value::Null) => Some(Value::Null),
                _ => None,
            };
            if let Some(value) = value {
                return Ok(Bound {
                    expr: Expr::Constant(value),
                    sql_type: function.result(),
                });
            }
        }
        Ok(Bound {
            sql_type: function.result(),
            expr: Expr::External(External(Arc::new(function)), vec![text]),
        })
    }
}

/// A name `RegInput::read` refuses, refused as it refuses it, or `Unsupported` for one the engine does not read.
fn read_failure(failure: Option<EngineError>) -> Unbound {
    failure.map_or(Unbound::Unsupported, Unbound::Refused)
}
