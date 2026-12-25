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
    /// `name`: an identifier of up to 63 bytes, held as `Text`.
    Name,
    /// `character varying` without a length, held as `Text`, as `information_schema`'s `character_data` columns send it.
    Varchar,
    /// `character`, held as `Text` padded with spaces to the length its type modifier gives, or as written without one; compared and read as text without its trailing spaces.
    Bpchar,
    Oid,
    /// `"char"`: one byte.
    Char,
    /// A type of PostgreSQL's catalog the engine reads and sends but does not compute with.
    Catalog(CatalogType),
    Unknown,
}

/// A type of PostgreSQL's catalog the engine passes through as PostgreSQL writes and sends it: any operator, function, cast or comparison over one falls back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogType {
    Bytea,
    Int2Vector,
    RegProc,
    /// `regtype`: a type's oid, written as `format_type` names the type.
    RegType,
    /// `regclass`: a relation's oid, written as its name, qualified when the search path does not find it by that name.
    RegClass,
    /// `regnamespace`: a schema's oid, written as its name.
    RegNamespace,
    Xid,
    OidVector,
    PgNodeTree,
    CharArray,
    NameArray,
    Int2Array,
    TextArray,
    Float4Array,
    OidArray,
    AclitemArray,
    PgLsn,
}

/// A value of a `CatalogType`: the text its output function writes, and the bytes its send function writes, none when the type has no send function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogValue {
    pub text: String,
    pub binary: Option<Vec<u8>>,
}

impl CatalogValue {
    /// The oid a reg type's value holds: the four bytes its send function writes.
    pub(crate) fn oid(&self) -> Option<u32> {
        match self.binary.as_deref() {
            Some(&[a, b, c, d]) => Some(u32::from_be_bytes([a, b, c, d])),
            _ => None,
        }
    }
}

/// A type with its type modifier, -1 for none, as PostgreSQL describes a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SqlType {
    pub pg_type: PgType,
    pub typmod: i32,
}

/// A value of a `PgType`, or NULL. An `Unknown` literal's value, and a `name`, is its `Text`. Two values are equal as PostgreSQL's `datumIsEqual` finds two constants equal: floats bit for bit, so a NaN constant matches itself and `-0` does not match `0`.
#[derive(Clone, Debug)]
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
    Oid(u32),
    /// A `"char"`'s byte.
    Char(u8),
    Catalog(Box<CatalogValue>),
}

impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Null, Value::Null) => true,
            (Value::Bool(left), Value::Bool(right)) => left == right,
            (Value::Int2(left), Value::Int2(right)) => left == right,
            (Value::Int4(left), Value::Int4(right)) => left == right,
            (Value::Int8(left), Value::Int8(right)) => left == right,
            (Value::Float4(left), Value::Float4(right)) => left.to_bits() == right.to_bits(),
            (Value::Float8(left), Value::Float8(right)) => left.to_bits() == right.to_bits(),
            (Value::Numeric(left), Value::Numeric(right)) => left == right,
            (Value::Text(left), Value::Text(right)) => left == right,
            (Value::Date(left), Value::Date(right)) => left == right,
            (Value::Time(left), Value::Time(right))
            | (Value::Timestamp(left), Value::Timestamp(right))
            | (Value::TimestampTz(left), Value::TimestampTz(right)) => left == right,
            (Value::Interval(left), Value::Interval(right)) => left == right,
            (Value::Oid(left), Value::Oid(right)) => left == right,
            (Value::Char(left), Value::Char(right)) => left == right,
            (Value::Catalog(left), Value::Catalog(right)) => left == right,
            _ => false,
        }
    }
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

/// The case a name is written in: capitals, a capital first letter, or lower case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Case {
    Upper,
    Title,
    Lower,
}

/// What a template pattern stands for, one variant per field `DCH_to_char` and `DCH_from_char` treat apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Key {
    Meridiem { periods: bool, lower: bool },
    Era { periods: bool, lower: bool },
    Century,
    DayName(Case),
    DayAbbreviation(Case),
    DayOfYear,
    DayOfMonth,
    WeekDay,
    Fraction(u32),
    Millisecond,
    Microsecond,
    Exact,
    Hour24,
    Hour12,
    IsoDayOfYear,
    IsoWeekDay,
    IsoWeek,
    IsoYear(u32),
    Julian,
    Minute,
    Month,
    MonthName(Case),
    MonthAbbreviation(Case),
    Offset,
    Quarter,
    RomanMonth { lower: bool },
    SecondsOfDay,
    Second,
    OffsetHours,
    OffsetMinutes,
    ZoneName { lower: bool },
    WeekOfYear,
    WeekOfMonth,
    YearWithComma,
    Year(u32),
}

/// A template pattern: its name, as the template wrote it, with its `FM` or `TM` prefix and its `TH` or `th` suffix.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Action {
    pub(crate) key: Key,
    pub(crate) name: &'static str,
    pub(crate) fill: bool,
    pub(crate) translated: bool,
    pub(crate) ordinal: Option<Case>,
}

/// What a literal character of a template is to `to_date`: a space, a separator, which is printable ASCII other than a letter or digit, or another character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LiteralKind {
    Space,
    Separator,
    Character,
}

/// One piece of a template: a pattern, or one literal character.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Node {
    Action(Action),
    Literal(char, LiteralKind),
}

/// The date and time text read with a template gives: its year (0 being 1 BC), month, day, hour, minute, second and microseconds, unchecked against the types' ranges, and the digits of `FF1` to `FF6`, 0 when none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ReadFields {
    pub(crate) year: i64,
    pub(crate) month: i64,
    pub(crate) day: i64,
    pub(crate) hour: i64,
    pub(crate) minute: i64,
    pub(crate) second: i64,
    pub(crate) micros: i64,
    pub(crate) precision: u32,
}
