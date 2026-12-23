//! The types and values the engine computes with, as PostgreSQL 17 has them.

use num_bigint::BigInt;

/// A PostgreSQL `numeric`: a finite decimal, `digits` × 10^-`scale` written with `scale` places, or NaN or an infinity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Numeric {
    Finite { digits: BigInt, scale: u32 },
    NaN,
    PositiveInfinity,
    NegativeInfinity,
}

/// A PostgreSQL type the engine computes with. `Unknown` is a quoted literal's type until its context gives it one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PgType {
    Bool,
    Int2,
    Int4,
    Int8,
    Float4,
    Float8,
    Numeric,
    Text,
    Unknown,
}

/// A type with its type modifier, -1 for none, as PostgreSQL describes a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SqlType {
    pub pg_type: PgType,
    pub typmod: i32,
}

/// A value of a `PgType`, or NULL. An `Unknown` literal's value is its `Text`.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int2(i16),
    Int4(i32),
    Int8(i64),
    Float4(f32),
    Float8(f64),
    Numeric(Numeric),
    Text(String),
}

/// What PostgreSQL 17's `pg_type` records for a type: its oid, the name `format_type` writes, its category letter, and whether it is its category's preferred type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TypeFacts {
    pub oid: u32,
    pub name: &'static str,
    pub category: char,
    pub preferred: bool,
}
