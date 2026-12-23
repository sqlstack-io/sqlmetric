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
    Date,
    Time,
    Timestamp,
    TimestampTz,
    Interval,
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
    /// Days from 2000-01-01; `i32::MIN` and `i32::MAX` are `-infinity` and `infinity`.
    Date(i32),
    /// Microseconds from midnight, up to and including 24:00:00.
    Time(i64),
    /// Microseconds from 2000-01-01 00:00:00; `i64::MIN` and `i64::MAX` are `-infinity` and `infinity`.
    Timestamp(i64),
    /// Microseconds from 2000-01-01 00:00:00 UTC; `i64::MIN` and `i64::MAX` are `-infinity` and `infinity`.
    TimestampTz(i64),
    Interval(Interval),
}

/// A PostgreSQL `interval`: months, days and microseconds, each kept apart; every field at its minimum or maximum is `-infinity` or `infinity`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Interval {
    pub months: i32,
    pub days: i32,
    pub micros: i64,
}

/// A session's time zone: a zone of the IANA database, or a fixed offset in seconds east of UTC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Named(chrono_tz::Tz),
    Fixed(i32),
}

/// What a session sets that the engine reads: `extra_float_digits` for floats; its `TimeZone`, none when it names a zone the engine does not know, so a statement that reads one falls back; and whether its `DateStyle` and `IntervalStyle` write dates and intervals as ISO and `postgres` do, else a statement with a date or time falls back; the time its transaction started, in microseconds from 2000-01-01 UTC, as `now()` answers it; and the time the statement's message arrived, as `statement_timestamp()` answers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session {
    pub extra_float_digits: i8,
    pub time_zone: Option<Zone>,
    pub iso_styles: bool,
    pub now: i64,
    pub statement_now: i64,
}

/// What PostgreSQL 17's `pg_type` records for a type: its oid, the name `format_type` writes, its category letter, and whether it is its category's preferred type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TypeFacts {
    pub oid: u32,
    pub name: &'static str,
    pub category: char,
    pub preferred: bool,
}
