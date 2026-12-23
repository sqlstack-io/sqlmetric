//! A statement bound to PostgreSQL 17's types: each expression with its type, each operator and function call resolved to what computes it.

use crate::values::models::{PgType, Session, SqlType, Value};

/// An expression and the type it answers.
#[derive(Clone, Debug)]
pub(crate) struct Bound {
    pub(crate) expr: Expr,
    pub(crate) sql_type: SqlType,
}

/// What a bound expression computes.
#[derive(Clone, Debug)]
pub(crate) enum Expr {
    /// A literal, already of the expression's type.
    Constant(Value),
    /// The statement's parameter at this index, counted from 0.
    Parameter(usize),
    /// Its input cast to the expression's type.
    Cast(Box<Bound>),
    /// An operator or function resolved to `Op`, its arguments cast to the types it takes, except the integer and float widths it takes mixed.
    Call(Op, Vec<Bound>),
    And(Box<Bound>, Box<Bound>),
    Or(Box<Bound>, Box<Bound>),
    Not(Box<Bound>),
    /// `IS NULL`, or `IS NOT NULL` when negated.
    IsNull(Box<Bound>, bool),
    /// `IS TRUE`, `IS FALSE` or `IS UNKNOWN` (none), negated by `IS NOT`.
    IsTruth(Box<Bound>, Option<bool>, bool),
    /// `IS NOT DISTINCT FROM` over its two arguments' `=` call, or `IS DISTINCT FROM` when negated.
    NotDistinct(Box<Bound>, bool),
    /// `left IN (list)` as the `=` call of `left` and each item, every one computed; `NOT IN` when negated.
    InList(Vec<Bound>, bool),
    /// A searched `CASE`: each condition and its result, then the `ELSE` result.
    Case(Vec<(Bound, Bound)>, Option<Box<Bound>>),
    Coalesce(Vec<Bound>),
    /// `NULLIF`: the `=` call of its arguments, answering NULL when it is true, else that call's first argument.
    NullIf(Box<Bound>),
    /// `GREATEST` when true, else `LEAST`, of its arguments, all of the expression's type.
    Extreme(bool, Vec<Bound>),
}

/// What an operator or function call computes, by the types of its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    Power,
    Negate,
    Identity,
    Abs,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    ShiftLeft,
    ShiftRight,
    Equal,
    NotEqual,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Sign,
    Round,
    RoundTo,
    Truncate,
    TruncateTo,
    Ceil,
    Floor,
    IntegerDivide,
    Gcd,
    Lcm,
    Factorial,
    Sqrt,
    Cbrt,
    Exp,
    Ln,
    Log10,
    DateTrunc,
    DatePart,
    Extract,
    Now,
    CurrentDate,
    LocalTimestamp,
    LocalTime,
    AtTimeZone,
    StatementTimestamp,
    ClockTimestamp,
    Age,
    JustifyHours,
    JustifyDays,
    JustifyInterval,
    IsFinite,
    MakeDate,
    MakeTime,
    MakeTimestamp,
    MakeTimestampTz,
    MakeInterval,
    ToTimestamp,
    ToChar,
    ToDate,
    ToTimestampText,
    TextConcat,
    Concat,
    ConcatWs,
    Length,
    OctetLength,
    Upper,
    Lower,
    Initcap,
    Substring,
    Position,
    Replace,
    Left,
    Right,
    Lpad,
    Rpad,
    Btrim,
    Ltrim,
    Rtrim,
    SplitPart,
    Reverse,
    Repeat,
    Md5,
    Ascii,
    Chr,
    ToHex,
    QuoteLiteral,
    QuoteNullable,
    StartsWith,
    Like,
    ILike,
    LikeEscape,
}

/// One form of an operator or function PostgreSQL 17 defines: the types it takes and answers, and what computes it.
#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub(crate) args: Vec<PgType>,
    pub(crate) result: PgType,
    pub(crate) op: Op,
}

/// Why a statement is not bound: the engine does not compute it, so it runs on the fallback whole, or PostgreSQL refuses it with this error.
#[derive(Clone, Debug)]
pub(crate) enum Unbound {
    Unsupported,
    Refused(crate::errors::EngineError),
}

/// A bound `SELECT` without `FROM`: its columns' names and expressions, its `WHERE` condition, and the types its parameters take.
#[derive(Clone, Debug)]
pub(crate) struct BoundSelect {
    pub(crate) names: Vec<String>,
    pub(crate) targets: Vec<Bound>,
    pub(crate) filter: Option<Bound>,
    pub(crate) parameters: Vec<PgType>,
    pub(crate) first_parameter: Option<usize>,
}

/// What binding a statement settles as it goes: the type of each `$n` parameter, none until a declared type or its context settles it, and the index of the first `$n` it meets; and the session whose settings its literals are read in.
#[derive(Debug)]
pub(crate) struct Binder {
    pub parameters: Vec<Option<PgType>>,
    pub first_parameter: Option<usize>,
    pub session: Session,
}
