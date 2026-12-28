//! The types and values the engine computes with, as PostgreSQL 17 has them.

use num_bigint::BigInt;

use crate::constants::{
    ARRAY_SUBSCRIPT_ERROR, ARRAY_TYPES, INFORMATION_SCHEMA, NULL_VALUE_NOT_ALLOWED,
    TIME_STAMP_PRECISION, VARHDRSZ,
};
use crate::errors::EngineError;
use crate::values::_helpers::text::arrays::array_from_text;
use crate::values::main::type_facts::type_facts;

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
    /// An array of the type, `ARRAY_TYPES` giving its oid and names; any number of dimensions, each with its own lower bound.
    Array(&'static PgType),
    /// `int2vector`: a one-dimensional array of `smallint`s indexed from 0, written as its elements separated by spaces.
    Int2Vector,
    /// `oidvector`: a one-dimensional array of `oid`s indexed from 0, written as its elements separated by spaces.
    OidVector,
    /// The `record` `information_schema._pg_expandarray` answers for an array of the type: the element `x`, of the type, and its position `n`, an `integer`.
    ExpandedArray(&'static PgType),
    /// The anonymous `record` a `ROW(...)` constructor builds, whose fields' types the engine does not track: written as `record_out` writes it, never sent in binary.
    Record,
    /// A type of PostgreSQL's catalog the engine reads and sends but does not compute with.
    Catalog(CatalogType),
    /// `json`: text a client reads as JSON, kept as written, which no operator compares.
    Json,
    Unknown,
}

/// A type of PostgreSQL's catalog the engine passes through as PostgreSQL writes and sends it: any operator, function, cast or comparison over one is refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CatalogType {
    Bytea,
    /// `regproc`: a function's oid, written as its name, qualified when other functions share it.
    RegProc,
    /// `regprocedure`: a function's oid, written as its name and argument types.
    RegProcedure,
    /// `regtype`: a type's oid, written as `format_type` names the type.
    RegType,
    /// `regclass`: a relation's oid, written as its name, qualified when the search path does not find it by that name.
    RegClass,
    /// `regnamespace`: a schema's oid, written as its name.
    RegNamespace,
    Xid,
    PgNodeTree,
    AclitemArray,
    PgLsn,
    /// `anyarray`: a column of statistics or a missing value, read only where every value is NULL.
    AnyArray,
    /// `inet`: a host's address, written without its mask when the mask covers the whole address, and with it when cast to text.
    Inet,
    /// `time with time zone`: a time of day and a zone offset, as `current_time` answers it.
    TimeTz,
}

/// A value of a `CatalogType`: the text its output function writes, and the bytes its send function writes, none when the type has no send function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogValue {
    pub text: String,
    pub binary: Option<Vec<u8>>,
}

/// An array type PostgreSQL 17's `pg_type` records for an element type the engine computes with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ArrayType {
    pub(crate) element: PgType,
    pub(crate) oid: u32,
    /// The name `format_type` writes.
    pub(crate) name: &'static str,
    pub(crate) typname: &'static str,
}

impl PgType {
    /// The type of this type's elements when it is an array, an `int2vector` or an `oidvector`.
    pub(crate) fn element_type(self) -> Option<PgType> {
        match self {
            PgType::Array(element) => Some(*element),
            PgType::Int2Vector => Some(PgType::Int2),
            PgType::OidVector => Some(PgType::Oid),
            _ => None,
        }
    }

    /// The array type of this element type, when the engine computes with one.
    pub(crate) fn array_type(self) -> Option<PgType> {
        ARRAY_TYPES
            .iter()
            .find(|each| each.element == self)
            .map(|each| PgType::Array(&each.element))
    }

    /// The names and types of this record type's fields, in order.
    pub(crate) fn fields(self) -> Option<[(&'static str, PgType); 2]> {
        match self {
            PgType::ExpandedArray(element) => Some([("x", *element), ("n", PgType::Int4)]),
            _ => None,
        }
    }

    /// The `ARRAY_TYPES` entry of this array type.
    pub(crate) fn array_facts(self) -> Option<&'static ArrayType> {
        match self {
            PgType::Array(element) => ARRAY_TYPES.iter().find(|each| each.element == *element),
            _ => None,
        }
    }
}

impl ArrayValue {
    /// The subscripts of dimension `dimension`, counted from 1, from its lower bound to its upper, or back when `reverse`; none for a dimension it does not have.
    pub(crate) fn subscripts(&self, dimension: i32, reverse: bool) -> Vec<Value> {
        let Ok(index) = usize::try_from(i64::from(dimension) - 1) else {
            return Vec::new();
        };
        let Some(dim) = self.dims.get(index) else {
            return Vec::new();
        };
        let ascending = dim.lower..dim.lower.saturating_add(dim.length);
        match reverse {
            true => ascending.rev().map(Value::Int4).collect(),
            false => ascending.map(Value::Int4).collect(),
        }
    }

    /// The records `information_schema._pg_expandarray` answers for this array, as its body `unnest($1) WITH ORDINALITY` computes them in PostgreSQL 17: each element, of every dimension in order, and its position from 1.
    pub(crate) fn expanded(&self) -> Vec<Value> {
        self.items
            .iter()
            .zip(1..)
            .map(|(element, position)| {
                Value::Record(Box::new(vec![element.clone(), Value::Int4(position)]))
            })
            .collect()
    }

    /// Whether `value` stacks after `first`, the first array kept, as `accumArrayResultArr` checks it: refused with 22004 for a NULL array, and with 2202E for an empty one or one whose dimensions differ from the first's.
    pub(crate) fn stacks_after(first: Option<&Value>, value: &Value) -> Result<(), EngineError> {
        let Value::Array(array) = value else {
            return Err(EngineError::new(
                NULL_VALUE_NOT_ALLOWED,
                "cannot accumulate null arrays",
            ));
        };
        match first {
            Some(Value::Array(first)) if first.dims != array.dims => Err(EngineError::new(
                ARRAY_SUBSCRIPT_ERROR,
                "cannot accumulate arrays of different dimensionality",
            )),
            _ if array.dims.is_empty() => Err(EngineError::new(
                ARRAY_SUBSCRIPT_ERROR,
                "cannot accumulate empty arrays",
            )),
            _ => Ok(()),
        }
    }

    /// The array `array_agg` and `ARRAY(subquery)` build of `kept`, NULLs kept: one dimension over them, empty for none, or, when `stacked`, their arrays as a further dimension starting at 1, each checked by `stacks_after`.
    pub(crate) fn accumulated(kept: Vec<Value>, stacked: bool) -> Result<ArrayValue, EngineError> {
        let length: i32 = i32::try_from(kept.len()).unwrap_or(i32::MAX);
        if kept.is_empty() {
            return Ok(ArrayValue {
                dims: Vec::new(),
                items: Vec::new(),
                vector: false,
            });
        }
        if !stacked {
            return Ok(ArrayValue {
                dims: vec![ArrayDim { lower: 1, length }],
                items: kept,
                vector: false,
            });
        }
        for value in &kept {
            ArrayValue::stacks_after(kept.first(), value)?;
        }
        let mut dims: Vec<ArrayDim> = vec![ArrayDim { lower: 1, length }];
        let mut items: Vec<Value> = Vec::new();
        for value in kept {
            if let Value::Array(array) = value {
                if dims.len() == 1 {
                    dims.extend(array.dims.iter().copied());
                }
                items.extend(array.items);
            }
        }
        Ok(ArrayValue {
            dims,
            items,
            vector: false,
        })
    }

    /// `text` read as an array, as `array_in` reads it, each element read by `read_element`, as the reg types read theirs from the catalog; refused as `array_in` refuses it, or with `read_element`'s refusal.
    pub(crate) fn read_with(
        text: &str,
        read_element: &dyn Fn(&str) -> Result<Value, Option<EngineError>>,
    ) -> Result<Value, Option<EngineError>> {
        array_from_text(text, read_element).map(|array| Value::Array(Box::new(array)))
    }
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

/// A type with its type modifier, -1 for none, as PostgreSQL describes a column, and the `information_schema` domain a value of it is, which for an array type is its elements' domain. Two types are equal when their type and modifier are, whatever their domains, since the engine computes with a domain's value as with its base type's; only what names a type reads the domain.
#[derive(Clone, Copy, Debug)]
pub struct SqlType {
    pub pg_type: PgType,
    pub typmod: i32,
    pub domain: Option<Domain>,
}

impl PartialEq for SqlType {
    fn eq(&self, other: &Self) -> bool {
        self.pg_type == other.pg_type && self.typmod == other.typmod
    }
}

impl Eq for SqlType {}

impl SqlType {
    /// The oid a column of this type is described by, as PostgreSQL's RowDescription describes it: a domain's base type's, an array of a domain's elements the domain's array type's.
    pub fn described_oid(self) -> u32 {
        match (self.pg_type, self.domain) {
            (PgType::Array(_), Some(domain)) => domain.oids().1,
            _ => type_facts(self.pg_type).oid,
        }
    }

    /// The type modifier a column of this type is described by: a domain value's is its domain's base modifier, as PostgreSQL's RowDescription reads a domain's `typtypmod`; an array of a domain's values, whose type is no domain, keeps its own.
    pub fn described_typmod(self) -> i32 {
        match (self.pg_type, self.domain) {
            (PgType::Array(_) | PgType::ExpandedArray(_), _) | (_, None) => self.typmod,
            (_, Some(domain)) => domain.base().typmod,
        }
    }

    /// The type's name as `pg_typeof` and an operator error name it: `information_schema.<domain>` for a domain's value, `information_schema.<domain>[]` for an array of them, else its type's name.
    pub(crate) fn type_name(self) -> String {
        match (self.domain, self.pg_type) {
            (Some(domain), PgType::Array(_)) => format!("{INFORMATION_SCHEMA}.{}[]", domain.name()),
            (Some(domain), pg_type) if !matches!(pg_type, PgType::ExpandedArray(_)) => {
                format!("{INFORMATION_SCHEMA}.{}", domain.name())
            }
            (_, pg_type) => type_facts(pg_type).name.to_owned(),
        }
    }

    /// The oid `array_send` and `record_send` write for a value of this type, an element or a field: the domain's when it is one, else its type's.
    pub(crate) fn element_oid(self) -> u32 {
        match self.domain {
            Some(domain) => domain.oids().0,
            None => type_facts(self.pg_type).oid,
        }
    }
}

/// A domain of PostgreSQL 17's `information_schema` a cast names. A value cast to one is cast to the domain's base type and modifier, which PostgreSQL also describes its column as, then checked against the domain's constraint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Domain {
    CardinalNumber,
    CharacterData,
    SqlIdentifier,
    TimeStamp,
    YesOrNo,
}

impl Domain {
    /// The domain named `name` in `information_schema`.
    pub(crate) fn named(name: &str) -> Option<Self> {
        Some(match name {
            "cardinal_number" => Self::CardinalNumber,
            "character_data" => Self::CharacterData,
            "sql_identifier" => Self::SqlIdentifier,
            "time_stamp" => Self::TimeStamp,
            "yes_or_no" => Self::YesOrNo,
            _ => return None,
        })
    }

    /// The domain's `pg_type.typname`.
    pub fn name(self) -> &'static str {
        match self {
            Self::CardinalNumber => "cardinal_number",
            Self::CharacterData => "character_data",
            Self::SqlIdentifier => "sql_identifier",
            Self::TimeStamp => "time_stamp",
            Self::YesOrNo => "yes_or_no",
        }
    }

    /// The domain's base type and modifier: `yes_or_no` is a `varchar(3)`, `time_stamp` a `timestamp(2) with time zone`.
    pub(crate) fn base(self) -> SqlType {
        let (pg_type, typmod) = match self {
            Self::CardinalNumber => (PgType::Int4, -1),
            Self::CharacterData => (PgType::Varchar, -1),
            Self::SqlIdentifier => (PgType::Name, -1),
            Self::TimeStamp => (PgType::TimestampTz, TIME_STAMP_PRECISION),
            Self::YesOrNo => (PgType::Varchar, 3 + VARHDRSZ),
        };
        SqlType {
            pg_type,
            typmod,
            domain: None,
        }
    }

    /// The domain whose `pg_type` oid is written `oid`, as a recorded catalog cell writes it.
    pub fn with_oid(oid: &str) -> Option<Self> {
        [
            Self::CardinalNumber,
            Self::CharacterData,
            Self::SqlIdentifier,
            Self::TimeStamp,
            Self::YesOrNo,
        ]
        .into_iter()
        .find(|domain| domain.oids().0.to_string() == oid)
    }

    /// The domain's base type as a value of the domain is typed: the base type and modifier, naming the domain.
    pub(crate) fn sql_type(self) -> SqlType {
        SqlType {
            domain: Some(self),
            ..self.base()
        }
    }

    /// The domain's `pg_type` oid and its array type's, as PostgreSQL 17's `information_schema` creates them.
    pub(crate) fn oids(self) -> (u32, u32) {
        match self {
            Self::CardinalNumber => (13295, 13294),
            Self::CharacterData => (13298, 13297),
            Self::SqlIdentifier => (13300, 13299),
            Self::TimeStamp => (13306, 13305),
            Self::YesOrNo => (13308, 13307),
        }
    }

    /// The name of the constraint the domain checks its values against, none for a domain without one.
    pub(crate) fn constraint(self) -> Option<&'static str> {
        match self {
            Self::CardinalNumber => Some("cardinal_number_domain_check"),
            Self::YesOrNo => Some("yes_or_no_check"),
            Self::CharacterData | Self::SqlIdentifier | Self::TimeStamp => None,
        }
    }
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
    Array(Box<ArrayValue>),
    /// A `record`'s fields, in order.
    Record(Box<Vec<Value>>),
}

/// An array's value: its dimensions, outermost first, none for an empty array, and its elements in row-major order; `vector` when it is an `int2vector` or `oidvector`, which write their elements apart from arrays.
#[derive(Clone, Debug, PartialEq)]
pub struct ArrayValue {
    pub dims: Vec<ArrayDim>,
    pub items: Vec<Value>,
    pub vector: bool,
}

/// One dimension of an array: the subscript of its first element and how many it holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArrayDim {
    pub lower: i32,
    pub length: i32,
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
            (Value::Array(left), Value::Array(right)) => left == right,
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

/// What a session sets that the engine reads: `extra_float_digits` for floats; its `TimeZone`, none when it names a zone the engine does not know, so a statement that reads one is refused; and whether its `DateStyle` and `IntervalStyle` write dates and intervals as ISO and `postgres` do, else a statement with a date or time is refused; the time its transaction started, in microseconds from 2000-01-01 UTC, as `now()` answers it; and the time the statement's message arrived, as `statement_timestamp()` answers it.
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
