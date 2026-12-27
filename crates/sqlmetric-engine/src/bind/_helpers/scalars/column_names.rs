//! The name PostgreSQL 17 gives an output column without an alias, as its `FigureColname` picks it.

use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::names::models::Identifier;

use crate::bind::_helpers::scalars::expressions::{information_schema_domain, sql_type};
use crate::values::models::{CatalogType, PgType};

/// The name of the column `expression` answers: a column's, a field's or a function's name, a subscripted array's name, `array` for an array constructor, a cast's input's name or else its type's name, an array type's element type's, a `CASE`'s `ELSE` result's name when that names it strongly, else `case`, `bool` for `true` or `false`, `exists` for `EXISTS`, a scalar subquery's first column's name, else `?column?`.
pub(crate) fn column_name(expression: &Expression) -> String {
    figured(expression)
        .0
        .unwrap_or_else(|| "?column?".to_owned())
}

/// The name `expression` gives its column, and how strongly: 2 for a function, 1 for a type or keyword, 0 for none.
fn figured(expression: &Expression) -> (Option<String>, u8) {
    match expression {
        Expression::Paren(paren) => figured(&paren.this),
        Expression::Function(function) if !matches!(function.name.as_str(), "@" | "|/" | "||/") => {
            let name: &str = function
                .qualified_name
                .last()
                .map_or(function.name.as_str(), |last| last.name.as_str());
            (Some(name.to_ascii_lowercase()), 2)
        }
        Expression::AggregateFunction(call) => {
            let name: &str = call
                .qualified_name
                .last()
                .map_or(call.name.as_str(), |last| last.name.as_str());
            (Some(name.to_ascii_lowercase()), 2)
        }
        Expression::WindowFunction(call) => figured(&call.this),
        Expression::Cast(cast) => match figured(&cast.this) {
            (_, strength) if strength <= 1 => (
                match (
                    information_schema_domain(&cast.to),
                    sql_type(&cast.to).map(|target| target.pg_type),
                ) {
                    (Some(domain), _) => Some(domain.name().to_owned()),
                    (None, Ok(PgType::Array(element))) => Some(typname(*element).to_owned()),
                    (None, Ok(target)) => Some(typname(target).to_owned()),
                    (None, Err(_)) => None,
                },
                1,
            ),
            named => named,
        },
        Expression::Column(column) => (Some(identifier_name(&column.name)), 2),
        Expression::Dot(dot) => (Some(identifier_name(&dot.field)), 2),
        Expression::AtTimeZone(_) => (Some("timezone".to_owned()), 2),
        Expression::Case(case) => match case.else_.as_ref().map(figured) {
            Some(named) if named.1 > 1 => named,
            _ => (Some("case".to_owned()), 1),
        },
        Expression::Boolean(_) => (Some("bool".to_owned()), 1),
        Expression::Exists(_) => (Some("exists".to_owned()), 2),
        Expression::ArrayFunc(_) => (Some("array".to_owned()), 2),
        Expression::Subscript(subscript) => figured(&subscript.this),
        Expression::Subquery(subquery) => first_target(&subquery.this),
        _ => (None, 0),
    }
}

/// The name a scalar subquery over `query` gives its column: its first output column's alias, else the name that column's expression gives, the leftmost query of a set operation deciding, as `FigureColnameInternal` reads a `SubLink`.
fn first_target(query: &Expression) -> (Option<String>, u8) {
    match query {
        Expression::Paren(paren) => first_target(&paren.this),
        Expression::Subquery(subquery) => first_target(&subquery.this),
        Expression::Union(node) => first_target(&node.left),
        Expression::Intersect(node) => first_target(&node.left),
        Expression::Except(node) => first_target(&node.left),
        Expression::Select(select) => match select.expressions.first() {
            Some(Expression::Alias(alias)) => (Some(identifier_name(&alias.alias)), 2),
            Some(target) => figured(target),
            None => (None, 0),
        },
        _ => (None, 0),
    }
}

/// The `pg_type.typname` of `pg_type`.
pub(crate) fn typname(pg_type: PgType) -> &'static str {
    match pg_type {
        PgType::Bool => "bool",
        PgType::Int2 => "int2",
        PgType::Int4 => "int4",
        PgType::Int8 => "int8",
        PgType::Float4 => "float4",
        PgType::Float8 => "float8",
        PgType::Numeric => "numeric",
        PgType::Text => "text",
        PgType::Date => "date",
        PgType::Time => "time",
        PgType::Timestamp => "timestamp",
        PgType::TimestampTz => "timestamptz",
        PgType::Interval => "interval",
        PgType::Name => "name",
        PgType::Json => "json",
        PgType::Varchar => "varchar",
        PgType::Bpchar => "bpchar",
        PgType::Oid => "oid",
        PgType::Char => "char",
        PgType::Int2Vector => "int2vector",
        PgType::OidVector => "oidvector",
        PgType::ExpandedArray(_) | PgType::Record => "record",
        PgType::Array(_) => pg_type
            .array_facts()
            .map_or("unknown", |array| array.typname),
        PgType::Catalog(catalog_type) => match catalog_type {
            CatalogType::Bytea => "bytea",
            CatalogType::RegProc => "regproc",
            CatalogType::RegProcedure => "regprocedure",
            CatalogType::RegType => "regtype",
            CatalogType::RegClass => "regclass",
            CatalogType::RegNamespace => "regnamespace",
            CatalogType::Xid => "xid",
            CatalogType::PgNodeTree => "pg_node_tree",
            CatalogType::AclitemArray => "_aclitem",
            CatalogType::PgLsn => "pg_lsn",
            CatalogType::AnyArray => "anyarray",
            CatalogType::Inet => "inet",
            CatalogType::TimeTz => "timetz",
        },
        PgType::Unknown => "unknown",
    }
}

/// `identifier` as PostgreSQL names it: as written when quoted, else folded to lower case.
pub(crate) fn identifier_name(identifier: &Identifier) -> String {
    match identifier.quoted {
        true => identifier.name.clone(),
        false => identifier.name.to_ascii_lowercase(),
    }
}
