//! A statement bound to PostgreSQL 17's types: each expression with its type, each operator and function call resolved to what computes it.

use std::sync::Arc;

use sqlbabel_syntax::Expression;

use crate::constants::{
    CHECK_VIOLATION, INFORMATION_SCHEMA, INTERNAL_ERROR, PG_TYPEOF, SQL_FUNCTION_CALLS,
    TIME_STAMP_PRECISION, VARHDRSZ, YES_OR_NO,
};
use crate::errors::EngineError;
use crate::execute::models::{MetricRequest, SemanticView, Table};
use crate::execute::types::{CatalogFunction, Relations};
use crate::values::main::type_facts::type_facts;
use crate::values::models::{CatalogType, CatalogValue, PgType, Session, SqlType, Value};

/// An expression and the type it answers.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Bound {
    pub(crate) expr: Expr,
    pub(crate) sql_type: SqlType,
}

/// What a bound expression computes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Expr {
    /// A literal, already of the expression's type.
    Constant(Value),
    /// The value of the row's column at this index, counted from 0.
    Column(usize),
    /// The statement's parameter at this index, counted from 0.
    Parameter(usize),
    /// The value of the enclosing query's expression at this index of the correlated subquery's `args`, which the subquery reads as PostgreSQL's SubPlan reads a parameter its parent sets for each row.
    Outer(usize),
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
    /// An aggregate call, which a grouped query computes over each group's rows; a grouped query's expressions read it as a column of the grouped row.
    Aggregate(Box<Aggregate>),
    /// A subquery in an expression: computed once when it reads no column of the query around it, else again for each row, over `args`.
    Sublink(Box<Sublink>),
    /// A window function call, which the query computes over each row's window once its rows are grouped and filtered; the query's expressions read it as a column the window step adds.
    Window(Box<WindowCall>),
    /// A catalog function the caller computes, over its arguments coerced to the types it takes.
    External(External, Vec<Bound>),
    /// `left op ANY (array)`, or `ALL`, as PostgreSQL's `ScalarArrayOpExpr` computes it.
    ArrayCompare(Box<ArrayCompare>),
}

/// `left op ANY (array)`, or `op ALL (array)` when `all`: `op`, a comparison, over `left`, already of the type it takes, and each element of `array`, an array of `element`s, each cast to `takes` when it is of another type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArrayCompare {
    pub(crate) all: bool,
    pub(crate) op: Op,
    pub(crate) left: Bound,
    pub(crate) array: Bound,
    pub(crate) element: PgType,
    pub(crate) takes: SqlType,
}

/// A catalog function `Relations::function` found; two are the same function when they have the same name and take the same types, as PostgreSQL finds two calls the same when they call one function.
#[derive(Clone, Debug)]
pub(crate) struct External(pub(crate) Arc<dyn CatalogFunction>);

impl PartialEq for External {
    fn eq(&self, other: &Self) -> bool {
        self.0.name() == other.0.name() && self.0.takes() == other.0.takes()
    }
}

/// `pg_typeof` over an argument of this type: it takes the argument as it is, computed as PostgreSQL computes any function's argument, and answers its type's `regtype` whatever the value.
#[derive(Debug)]
pub(crate) struct TypeOf(pub(crate) SqlType);

impl CatalogFunction for TypeOf {
    fn name(&self) -> String {
        PG_TYPEOF.to_owned()
    }

    fn takes(&self) -> Vec<SqlType> {
        vec![self.0]
    }

    fn result(&self) -> SqlType {
        SqlType {
            pg_type: PgType::Catalog(CatalogType::RegType),
            typmod: -1,
        }
    }

    fn strict(&self) -> bool {
        false
    }

    fn call(&self, _: &[Value]) -> Result<Value, EngineError> {
        let facts = type_facts(self.0.pg_type);
        Ok(Value::Catalog(Box::new(CatalogValue {
            text: facts.name.to_owned(),
            binary: Some(facts.oid.to_be_bytes().to_vec()),
        })))
    }
}

/// A domain of PostgreSQL 17's `information_schema` a cast names. A value cast to one is cast to the domain's base type and modifier, which PostgreSQL also describes its column as, then checked against the domain's constraint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Domain {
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
    pub(crate) fn name(self) -> &'static str {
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
        SqlType { pg_type, typmod }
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

/// The check of a domain with a constraint over a value of its base type: the value as it is when the constraint holds, else 23514 as `domain_check_input` raises it. A NULL passes, as a check that answers NULL holds.
#[derive(Debug)]
pub(crate) struct DomainCheck(pub(crate) Domain);

impl CatalogFunction for DomainCheck {
    fn name(&self) -> String {
        format!("{INFORMATION_SCHEMA}.{}", self.0.name())
    }

    fn takes(&self) -> Vec<SqlType> {
        vec![self.0.base()]
    }

    fn result(&self) -> SqlType {
        self.0.base()
    }

    fn strict(&self) -> bool {
        true
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        let holds: bool = match (self.0, args) {
            (Domain::CardinalNumber, [Value::Int4(value)]) => *value >= 0,
            (Domain::YesOrNo, [Value::Text(value)]) => YES_OR_NO.contains(&value.as_str()),
            _ => {
                return Err(EngineError::new(
                    INTERNAL_ERROR,
                    format!("{} checked over the wrong arguments", self.name()),
                ));
            }
        };
        match (holds, self.0.constraint()) {
            (false, Some(constraint)) => Err(EngineError::new(
                CHECK_VIOLATION,
                format!(
                    "value for domain {} violates check constraint \"{constraint}\"",
                    self.name()
                ),
            )),
            _ => Ok(args[0].clone()),
        }
    }

    fn can_fail(&self) -> bool {
        true
    }
}

/// `information_schema._pg_truetypid` or `_pg_truetypmod`, named `name`, answering the value its SQL body computed as it is. PostgreSQL does not inline the function, as its body is not strict, so its planner costs the call at a SQL function's `procost`.
#[derive(Debug)]
pub(crate) struct TrueType {
    pub(crate) name: &'static str,
    pub(crate) sql_type: SqlType,
}

impl CatalogFunction for TrueType {
    fn name(&self) -> String {
        format!("{INFORMATION_SCHEMA}.{}", self.name)
    }

    fn takes(&self) -> Vec<SqlType> {
        vec![self.sql_type]
    }

    fn result(&self) -> SqlType {
        self.sql_type
    }

    fn strict(&self) -> bool {
        false
    }

    fn call(&self, args: &[Value]) -> Result<Value, EngineError> {
        Ok(args.first().cloned().unwrap_or(Value::Null))
    }

    fn calls(&self) -> u32 {
        SQL_FUNCTION_CALLS
    }
}

/// A window function call: what it computes, its arguments, and the window it computes over.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindowCall {
    pub(crate) function: WindowFunction,
    pub(crate) args: Vec<Bound>,
    pub(crate) window: Window,
}

/// What a window function computes over a row's partition or frame: an aggregate over the frame, its own arguments and `FILTER` in the aggregate, or one of PostgreSQL 17's built-in window functions.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum WindowFunction {
    Aggregate(Box<Aggregate>),
    RowNumber,
    Rank,
    DenseRank,
    PercentRank,
    CumeDist,
    Ntile,
    Lag,
    Lead,
    FirstValue,
    LastValue,
    NthValue,
}

/// A window: its `PARTITION BY` expressions, its `ORDER BY` items, each an expression with whether it sorts descending and puts NULLs first, and its frame.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Window {
    pub(crate) partition: Vec<Bound>,
    pub(crate) order: Vec<(Bound, bool, bool)>,
    pub(crate) frame: Frame,
}

/// A window frame: its mode, its start and end, the rows it excludes, and whether the query wrote it, which a window copying another may not.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) written: bool,
    pub(crate) kind: FrameKind,
    pub(crate) start: FrameBound,
    pub(crate) end: FrameBound,
    pub(crate) exclusion: Exclusion,
}

/// How a frame counts its offsets: in rows, in values of its one `ORDER BY` column, or in peer groups.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FrameKind {
    Rows,
    Range,
    Groups,
}

/// Where a frame starts or ends; an offset is an expression of no column, a `bigint` for `ROWS` and `GROUPS`, of the type `in_range` takes for `RANGE`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum FrameBound {
    UnboundedPreceding,
    Preceding(Bound),
    CurrentRow,
    Following(Bound),
    UnboundedFollowing,
}

/// The rows of its frame a row's window leaves out: none, the row itself, its peer group, or its peers but itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Exclusion {
    NoOthers,
    CurrentRow,
    Group,
    Ties,
}

/// A set-returning function read in `FROM`: its call, whose arguments read no column and whose type is its values'; whether it adds each row's position as a `bigint` column; the most rows it answers; and whether computing them can raise an error.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FunctionScan {
    pub(crate) call: Bound,
    pub(crate) ordinality: bool,
    pub(crate) rows: usize,
    pub(crate) fails: bool,
}

/// The set-returning function calls of a `SELECT`'s output columns, as PostgreSQL's `ProjectSet` computes them: for each input row, each call's values over it, in lockstep, the shorter ones padded with NULL, each value row the input row followed by one value of each call; an input row for which every call answers no value answers no row. `rows` is the most values a call can answer for one input row, and `fails` whether computing them can raise an error.
#[derive(Clone, Debug)]
pub(crate) struct SetExpansion {
    pub(crate) input: Plan,
    pub(crate) calls: Vec<Bound>,
    pub(crate) rows: usize,
    pub(crate) fails: bool,
}

/// One window step: its partition keys, sorted as `transformGroupClause` sorts them, and order keys over the input row's columns, its frame, and the window function calls it computes, their arguments over the input row; its rows are the input's, sorted, each followed by every call's result.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WindowClause {
    pub(crate) partition: Vec<SortKey>,
    pub(crate) order: Vec<SortKey>,
    pub(crate) frame: Frame,
    pub(crate) calls: Vec<WindowCall>,
    /// Set when the statement's row limit reads this step's rows as they come, so it may stop before a row whose call fails, as PostgreSQL's `WindowAgg` under a `Limit` does.
    pub(crate) lazy: bool,
}

/// What a subquery in an expression answers, as PostgreSQL's sublink kinds do: `EXISTS`, whether it has a row; a scalar subquery, its one row's one column, NULL for none, refused with 21000 for more; `ANY`, as `IN` and `= ANY` are, whether its test holds for some row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SublinkKind {
    Exists,
    Scalar,
    Any,
    /// `ARRAY(subquery)`: its rows' column as an array.
    Array,
}

/// A subquery in an expression: its kind; its query, which reads no column of the query around it, so PostgreSQL computes it once, when first needed; the slot its rows are kept in once computed; and for `ANY` the value it compares, over the outer row, and its test over that value and a row's column, read as columns 0 and 1.
#[derive(Clone, Debug)]
pub(crate) struct Sublink {
    pub(crate) kind: SublinkKind,
    pub(crate) query: BoundQuery,
    pub(crate) slot: usize,
    pub(crate) left: Option<Bound>,
    pub(crate) test: Option<Bound>,
    /// The expressions of the query around it the subquery reads, over that query's row, in the order its `Expr::Outer` reads them; none for a subquery computed once.
    pub(crate) args: Vec<Bound>,
}

impl PartialEq for Sublink {
    /// Two sublinks are the same when binding made them as one.
    fn eq(&self, other: &Sublink) -> bool {
        self.slot == other.slot
    }
}

/// An aggregate function PostgreSQL 17 computes, by what it computes from its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggregateFunction {
    /// `count(*)`: the rows.
    CountRows,
    /// `count(x)`: the rows whose argument is not NULL.
    Count,
    Sum,
    Avg,
    Min,
    Max,
    /// `bool_and` and `every`.
    BoolAnd,
    BoolOr,
    StringAgg,
    /// `array_agg`: its arguments as an array, NULLs kept, or arrays stacked as a further dimension.
    ArrayAgg,
    BitAnd,
    BitOr,
    /// `var_samp` and `variance`.
    VarSamp,
    VarPop,
    /// `stddev_samp` and `stddev`.
    StddevSamp,
    StddevPop,
}

/// A window function's call as written: its name, lowercased, its arguments, whether it has `DISTINCT`, its `FILTER` condition and its `ORDER BY` items.
#[derive(Clone, Debug)]
pub(crate) struct WrittenCall<'a> {
    pub(crate) name: String,
    pub(crate) args: &'a [sqlbabel_syntax::Expression],
    pub(crate) distinct: bool,
    pub(crate) filter: Option<&'a sqlbabel_syntax::Expression>,
    pub(crate) order_by: &'a [sqlbabel_syntax::expressions::queries::models::Ordered],
}

/// An aggregate call as written: its function, its arguments, whether it has `DISTINCT`, its `FILTER` condition and its `ORDER BY` items.
#[derive(Clone, Copy, Debug)]
pub(crate) struct AggregateCall<'a> {
    pub(crate) function: AggregateFunction,
    pub(crate) args: &'a [sqlbabel_syntax::Expression],
    pub(crate) distinct: bool,
    pub(crate) filter: Option<&'a sqlbabel_syntax::Expression>,
    pub(crate) order_by: &'a [sqlbabel_syntax::expressions::queries::models::Ordered],
}

/// An aggregate call: its function, its arguments, whether it reads each distinct argument list once, its `FILTER` condition, and its `ORDER BY`: expressions computed after the arguments, sorted by `order`, whose columns count the arguments first. `comparisons` compare its arguments, which `DISTINCT`, `min` and `max` read.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Aggregate {
    pub(crate) function: AggregateFunction,
    pub(crate) args: Vec<Bound>,
    pub(crate) distinct: bool,
    pub(crate) filter: Option<Bound>,
    pub(crate) order_exprs: Vec<Bound>,
    pub(crate) order: Vec<SortKey>,
    pub(crate) comparisons: Vec<Comparison>,
}

/// What an operator or function call computes, by the types of its arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    /// `ARRAY[...]` over its elements.
    MakeArray,
    /// `ROW(...)` over its fields: a record of their values, NULL ones too.
    MakeRow,
    /// `ARRAY[...]` over arrays, stacked as a further dimension.
    StackArrays,
    /// `array_to_string`: an array's elements as text, joined by a delimiter, NULLs skipped or written as the NULL text; NULL for a NULL array or delimiter.
    ArrayToString,
    /// `string_to_array`: a text split at a delimiter, at each character for a NULL one, the parts equal to the NULL text read as NULL; NULL for a NULL text.
    StringToArray,
    /// An array's element at its arguments' subscripts, NULL when there is none.
    Subscript,
    /// A slice of an array, its arguments each dimension's lower and upper bound in turn, the bounds whose bit is set (the lower bound of dimension `i` at bit `2i`, its upper at `2i + 1`) omitted and read as the array's own.
    Slice(u16),
    /// `array_cat`, `anyarray || anyarray`: two arrays joined along their first dimension, or one appended or prepended as an element of the other, which has one more dimension; a NULL array reads as empty.
    ArrayCat,
    /// `array_append`, `anyarray || anyelement`: an element after a one-dimensional array's last; a NULL array reads as empty.
    ArrayAppend,
    /// `array_prepend`, `anyelement || anyarray`: an element before a one-dimensional array's first, the array keeping its lower bound; a NULL array reads as empty.
    ArrayPrepend,
    ArrayLower,
    ArrayUpper,
    ArrayLength,
    ArrayNdims,
    Cardinality,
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
    /// `generate_series`, computed only by the step reading its values: a function scan in `FROM`, or the expansion of a `SELECT`'s output columns.
    GenerateSeries,
    /// `unnest` of an array, computed as `GenerateSeries` is.
    Unnest,
    /// `generate_subscripts` of an array, a dimension and whether to reverse them, computed as `GenerateSeries` is.
    GenerateSubscripts,
    /// `information_schema._pg_expandarray` of an array: a record of each element and its position from 1, computed as `GenerateSeries` is.
    ExpandArray,
    /// A record's field, its arguments the record and the field's index.
    RecordField,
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
    /// `current_time`: the transaction's start as a time of day in the session's time zone, with that zone's offset then.
    CurrentTime,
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
    Format,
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
    RegexMatch,
    RegexIMatch,
    SimilarToEscape,
}

/// One form of an operator or function PostgreSQL 17 defines: the types it takes and answers, and what computes it.
#[derive(Clone, Debug)]
pub(crate) struct Signature {
    pub(crate) args: Vec<PgType>,
    pub(crate) result: PgType,
    pub(crate) op: Op,
}

/// Why a statement is not bound: the engine does not compute it, so it is refused with 0A000, or PostgreSQL refuses it with this error.
#[derive(Clone, Debug)]
pub(crate) enum Unbound {
    Unsupported,
    Refused(crate::errors::EngineError),
}

/// A bound statement: its query, the types its parameters take, the index of the first it reads, and the expressions PostgreSQL's planner folds, in the order it folds them.
#[derive(Clone, Debug)]
pub(crate) struct BoundSelect {
    pub(crate) query: BoundQuery,
    pub(crate) parameters: Vec<PgType>,
    pub(crate) first_parameter: Option<usize>,
    pub(crate) folds: Vec<Fold>,
}

/// Expressions PostgreSQL's planner folds together: a list, or a condition's `AND` list, whose folding stops at a part that folds to false; skipped when any of `excluded_by`, the `AND` lists of conditions on a subquery the expressions belong to, proves that subquery empty, as PostgreSQL then never plans it.
#[derive(Clone, Debug)]
pub(crate) struct Fold {
    pub(crate) exprs: Vec<Bound>,
    pub(crate) conjunction: bool,
    pub(crate) excluded_by: Vec<Vec<Vec<Bound>>>,
}

/// A query's expressions as PostgreSQL's planner folds them: its materialized common table expressions first, then its output columns, each `AND` list of conditions, its `OFFSET` and `LIMIT`, its `VALUES` lists, and last a set operation's branches.
#[derive(Clone, Debug, Default)]
pub(crate) struct QueryFolds {
    pub(crate) first: Vec<Fold>,
    pub(crate) targets: Vec<Bound>,
    pub(crate) quals: Vec<Vec<Bound>>,
    pub(crate) limits: Vec<Bound>,
    pub(crate) values: Vec<Vec<Bound>>,
    pub(crate) last: Vec<Fold>,
}

/// How a query computes its rows, each step reading the rows of the one inside it, as PostgreSQL's plan nodes do.
#[derive(Clone, Debug)]
pub(crate) enum Plan {
    /// One row of no columns, which a `SELECT` without `FROM` reads.
    OneRow,
    /// Every row of a relation the engine reads whole.
    Table(Arc<Table>),
    /// Every row of the first input joined with every row of the second, the first's columns first, as a comma between two relations of a `FROM` joins them.
    Product(Box<Plan>, Box<Plan>),
    /// `VALUES`: each row's expressions, already of their column's type.
    Values(Vec<Vec<Bound>>),
    /// The rows each condition holds for, tried in order until one is not true, as `ExecQual` tries a qual list.
    Filter(Box<Plan>, Vec<Bound>),
    /// The input's rows when every condition, which reads no column, is true, tried once before any row, as a gating `Result` node's one-time filter; else none.
    Gate(Box<Plan>, Vec<Bound>),
    /// Each row's expressions over its input row.
    Project(Box<Plan>, Vec<Bound>),
    /// The rows ordered by the keys, the first deciding.
    Sort(Box<Plan>, Vec<SortKey>),
    /// `OFFSET`, then `LIMIT`: each a `bigint` expression of no column, NULL for none.
    Limit(Box<Plan>, Option<Bound>, Option<Bound>),
    /// The first row of each run of rows equal in the columns of these comparisons, which a `DISTINCT` or `DISTINCT ON` reads over rows sorted by those columns first.
    Unique(Box<Plan>, Vec<Comparison>),
    /// A set operation over two inputs of the same column types, compared in each column.
    SetOperation(SetOperation, Box<Plan>, Box<Plan>, Vec<Comparison>),
    /// A subquery PostgreSQL plans apart: its rows, and the `AND` lists of conditions on it that, when they prove it empty, mean PostgreSQL never plans it, so its folds are skipped.
    Subquery(Box<BoundQuery>, Vec<Vec<Bound>>),
    /// An outer join of the two inputs' rows: each pair the conditions hold for, and each row of the kept sides no row of the other matches, with NULLs for the other's columns.
    OuterJoin(JoinSide, Box<Plan>, Box<Plan>, Vec<Bound>),
    /// The rows of a function in `FROM`.
    FunctionScan(Box<FunctionScan>),
    /// The rows of one metric query over a semantic view, fetched when first read.
    MetricScan(Box<MetricScan>),
    /// The input's rows expanded by the set-returning function calls of a `SELECT`'s output columns.
    SetExpand(Box<SetExpansion>),
    /// The input's rows sorted by the window's partition and order, rows equal in both kept in their order, each followed by the results of its window function calls.
    Window(Box<Plan>, Box<WindowClause>),
    /// The input's rows grouped by the values of the grouping expressions, equal by the comparisons, which read the grouped row's columns: one row per group of those values then each aggregate's result; one row with no grouping expressions, even over no rows.
    Aggregate(Box<Plan>, Vec<Bound>, Vec<Comparison>, Vec<Aggregate>),
    /// A recursive query's rows: its non-recursive term's, then its recursive term's over them, step after step until a step answers none.
    RecursiveUnion(Box<RecursiveUnion>),
    /// The rows a recursive term reads of its own query, numbered as `RecursiveUnion::work_table`: those its last step answered, of these column types.
    WorkTable(usize, Vec<SqlType>),
}

/// A recursive query, `non_recursive UNION [ALL] recursive`, as PostgreSQL's `RecursiveUnion` computes it: the non-recursive term's rows go to the work table, then the recursive term runs over the work table, its rows forming the next one, until it answers none. Without `ALL`, a row equal by `comparisons` to one answered before is dropped, from the answer and the work table alike.
#[derive(Clone, Debug)]
pub(crate) struct RecursiveUnion {
    pub(crate) work_table: usize,
    pub(crate) types: Vec<SqlType>,
    pub(crate) all: bool,
    pub(crate) non_recursive: Plan,
    pub(crate) recursive: Plan,
    pub(crate) comparisons: Vec<Comparison>,
}

/// A sort key: how its column compares, and whether it sorts descending and puts NULLs first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SortKey {
    pub(crate) comparison: Comparison,
    pub(crate) descending: bool,
    pub(crate) nulls_first: bool,
}

/// A column and the `<` PostgreSQL resolves for its type, over a row of two values: the left as column 0 and the right as column 1. Two values neither of which is less than the other are equal, as a btree operator class orders them.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Comparison {
    pub(crate) column: usize,
    pub(crate) less: Bound,
}

/// `UNION`, `INTERSECT` or `EXCEPT`, keeping duplicates when `ALL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SetOperation {
    Union { all: bool },
    Intersect { all: bool },
    Except { all: bool },
}

/// The parts of a `UNION`, `INTERSECT` or `EXCEPT` the engine binds, read from SQLBabel's three node types alike; `foreign` when it uses a clause PostgreSQL lacks or the engine does not compute.
#[derive(Debug)]
pub(crate) struct SetParts<'a> {
    pub(crate) operation: SetOperation,
    pub(crate) left: &'a sqlbabel_syntax::Expression,
    pub(crate) right: &'a sqlbabel_syntax::Expression,
    pub(crate) with: Option<&'a sqlbabel_syntax::expressions::queries::models::With>,
    pub(crate) order_by: Option<&'a sqlbabel_syntax::expressions::queries::models::OrderBy>,
    pub(crate) limit: Option<&'a sqlbabel_syntax::Expression>,
    pub(crate) offset: Option<&'a sqlbabel_syntax::Expression>,
    pub(crate) foreign: bool,
}

/// A `SELECT`'s output columns, by name, then the columns its `ORDER BY` and `DISTINCT ON` sort by beyond them: `width` are output.
#[derive(Clone, Debug)]
pub(crate) struct OutputColumns {
    pub(crate) names: Vec<String>,
    pub(crate) columns: Vec<Bound>,
    pub(crate) width: usize,
}

/// The clause an item sorting a `SELECT`'s rows belongs to: `ORDER BY`, under a `SELECT DISTINCT` when `distinct`, or `DISTINCT ON`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SortClause {
    OrderBy { distinct: bool },
    DistinctOn,
}

/// A column a query's expressions can read: the relation it belongs to, by its alias, its name, and what it reads: a column of the row, or a pulled-up subquery's expression over it.
#[derive(Clone, Debug)]
pub(crate) struct ScopeColumn {
    /// The schema of the relation the column is read from, when a name qualified by its schema reads it: a semantic view's, named without an alias.
    pub(crate) schema: Option<String>,
    pub(crate) relation: Option<String>,
    pub(crate) name: String,
    pub(crate) expr: Bound,
    /// Whether the engine reads the column: false for a column of a type it does not compute with, whose type is a stand-in.
    pub(crate) readable: bool,
    /// Whether only a name qualified by its relation reads the column, and an unqualified `*` leaves it out: a column a `USING` or `NATURAL` join merges.
    pub(crate) qualified_only: bool,
    /// Whether a `USING` or `NATURAL` join made the column by merging the columns of its sides, which PostgreSQL reads as the expression over them its join gives.
    pub(crate) merged: bool,
    /// The `pg_catalog` table whose row type a whole-row reference to the column's relation has, as `a.*` over `pg_attribute a` passes a `pg_attribute`; none for a subquery's, a function's or another relation's column, whose whole row is a `record`.
    pub(crate) row_type: Option<String>,
}

/// A `FROM` clause as PostgreSQL's planner flattens it, simple subqueries pulled up into it: its base relations, whose rows join in order; the columns its query reads, as expressions over that joined row; each `AND` list of conditions, a pulled-up subquery's before the ones around it; and the `VALUES` lists it folds.
#[derive(Clone, Debug, Default)]
pub(crate) struct Flat {
    pub(crate) bases: Vec<Base>,
    pub(crate) scope: Vec<ScopeColumn>,
    pub(crate) quals: Vec<Vec<Bound>>,
    pub(crate) values: Vec<Vec<Bound>>,
    /// The `AND` lists of conditions an outer join applies inside itself, which PostgreSQL's planner still folds with the query's.
    pub(crate) folded: Vec<Vec<Bound>>,
    /// A grouped `SELECT`'s `GROUP BY` expressions and `HAVING` condition, over this `FROM`'s columns.
    pub(crate) grouping: Option<Grouping>,
}

/// A grouped `SELECT`'s `GROUP BY` expressions and `HAVING` condition, which may call aggregates, bound over its `FROM` columns as PostgreSQL's parse analysis reads them: each column a reference to a column of the scope, by its index, before pulled-up subqueries replace it with what it computes.
#[derive(Clone, Debug, Default)]
pub(crate) struct Grouping {
    pub(crate) groups: Vec<Bound>,
    pub(crate) having: Option<Bound>,
}

/// Where binding meets an aggregate or window function call: in an expression that may call either; in `HAVING`, which may call an aggregate but no window function; inside a window function's arguments or window, which may call an aggregate but no window function; inside an aggregate's arguments; in a clause that refuses both by its name; or where the engine does not compute either.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AggregateContext {
    Allowed,
    Having,
    Window,
    Nested,
    Refused(&'static str),
    Unknown,
}

/// A base relation of a flattened `FROM`: what its rows come from, and how many columns each has.
#[derive(Clone, Debug)]
pub(crate) struct Base {
    pub(crate) source: Source,
    pub(crate) width: usize,
}

/// Where a base relation's rows come from.
#[derive(Clone, Debug)]
pub(crate) enum Source {
    /// One row of no columns: a pulled-up `VALUES` row or subquery without `FROM`.
    OneRow,
    Table(Arc<Table>),
    Values(Vec<Vec<Bound>>),
    /// A subquery PostgreSQL plans apart: its unused output columns may be dropped and its folds come after the query's.
    Subquery(BoundQuery),
    /// A materialized common table expression, computed whole.
    Materialized(BoundQuery),
    /// An outer join of two flattened `FROM` items, its columns the left's then the right's.
    OuterJoin(Box<OuterJoin>),
    /// A set-returning function, computed whole on its first row.
    Function(Box<FunctionScan>),
    /// A semantic view, read only through one metric query per aggregate over it.
    View(Arc<SemanticView>),
    /// A semantic view's rows for one metric query, one per group: its columns the view's, NULL in those the query does not read.
    Metric(Box<MetricScan>),
}

/// One metric query over a view, whose rows stand for the view's under an aggregate: each grouped dimension in the view columns of `group_columns`, in the order of the request's `group_by`, each read metric in its view column, the rest NULL.
#[derive(Clone, Debug)]
pub(crate) struct MetricScan {
    pub(crate) view: Arc<SemanticView>,
    pub(crate) request: MetricRequest,
    /// The conditions on the view its request's filters write, written again in each execution's session.
    pub(crate) quals: Vec<Bound>,
    pub(crate) group_columns: Vec<Vec<usize>>,
}

/// Which rows an outer join keeps that its condition matches with no row of the other side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JoinSide {
    Left,
    Right,
    Full,
}

/// An outer join: which side's unmatched rows it keeps, its two sides, and its `ON` conditions over the left's columns then the right's, each side's columns its scope's.
#[derive(Clone, Debug)]
pub(crate) struct OuterJoin {
    pub(crate) side: JoinSide,
    pub(crate) left: Flat,
    pub(crate) right: Flat,
    pub(crate) on: Vec<Bound>,
}

/// A common table expression a query can read: its name, its bound query, its definition, which a reference that inlines it binds again with the expressions before it in reach (`reach`), how many references read it, and whether they inline it.
#[derive(Clone, Debug)]
pub(crate) struct NamedQuery {
    pub(crate) name: String,
    pub(crate) query: BoundQuery,
    pub(crate) definition: sqlbabel_syntax::Expression,
    pub(crate) columns: Vec<String>,
    pub(crate) reach: usize,
    pub(crate) references: usize,
    pub(crate) inline: bool,
    /// `MATERIALIZED` when true, `NOT MATERIALIZED` when false, neither when none.
    pub(crate) materialized: Option<bool>,
    pub(crate) role: CteRole,
}

/// What a name in a `WITH` stands for: a common table expression; a recursive one, which is never inlined; its own work table, while its recursive term is bound; or, under `WITH RECURSIVE`, one bound later, which a reference refuses as `Unsupported`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CteRole {
    Plain,
    Recursive,
    WorkTable,
    Later,
}

/// A bound query: its columns' names and types, the plan computing its rows, the expressions PostgreSQL's planner folds for it, and the output columns it may replace with NULL when an outer query reads none of them, as `remove_unused_subquery_outputs` does: none for a set operation or a plain `DISTINCT`, else those its `ORDER BY` and `DISTINCT ON` do not sort by; and whether its plan ends with a projection cutting back the columns its `ORDER BY` added.
#[derive(Clone, Debug)]
pub(crate) struct BoundQuery {
    pub(crate) names: Vec<String>,
    pub(crate) types: Vec<SqlType>,
    pub(crate) plan: Plan,
    pub(crate) folds: QueryFolds,
    pub(crate) prunable: Vec<usize>,
    pub(crate) trimmed: bool,
}

/// What binding a statement settles as it goes: the type of each `$n` parameter, none until a declared type or its context settles it, and the index of the first `$n` it meets; the session whose settings its literals are read in; the columns and common table expressions in reach; and where it finds the relations it names.
#[derive(Debug)]
pub(crate) struct Binder<'a> {
    pub parameters: Vec<Option<PgType>>,
    pub first_parameter: Option<usize>,
    pub session: Session,
    /// The columns the expression being bound reads, as the row its plan step reads.
    pub scope: Vec<ScopeColumn>,
    /// The common table expressions in reach, innermost last.
    pub ctes: Vec<NamedQuery>,
    /// Where the relations a `FROM` clause names are found.
    pub relations: &'a dyn Relations,
    /// Set when the statement must be refused once bound, which binding goes on past, so every common table expression's references are counted.
    pub declined: bool,
    /// Set when a query joining relations projects an expression that can fail and reads its rows in join order, so a row limit anywhere in the statement could stop it before the row PostgreSQL's join order would fail on.
    pub cut_risk: bool,
    /// Set when a window function call's argument can fail, so a row limit stopping the statement's rows early decides whether PostgreSQL computes the failing row.
    pub window_risk: bool,
    /// Set when the statement has a `LIMIT`, `OFFSET` or `FETCH FIRST`.
    pub limits_rows: bool,
    /// What an aggregate call met now binds to.
    pub aggregates: AggregateContext,
    /// How many subqueries in expressions binding has met, each kept in its own slot.
    pub sublinks: usize,
    /// The windows the `WINDOW` clause of the `SELECT` being bound names, bound.
    pub named_windows: Vec<(String, Window)>,
    /// The queries around the subquery being bound, innermost last, whose columns it may read.
    pub outer: Vec<OuterScope>,
    /// While a grouped query's expressions are bound over references to its `FROM` columns, which of those columns are constants pulled up from a one-row `VALUES` or subquery; empty otherwise.
    pub var_constants: Vec<bool>,
    /// The `AND` and `OR` lists of the `SELECT` being bound that a folded part settled, dropped from its expressions where grouping may apply, kept until its grouping is known: an aggregate one calls still groups the query, and a column one reads outside an aggregate must be grouped, as PostgreSQL's parse analysis checks them before its planner folds them away.
    pub dropped: Vec<Bound>,
    /// The `GROUP BY` items of the `SELECT` being bound that a folded part settled, as written before it was dropped: a column a list in `dropped` reads is grouped when that list is one of these, as PostgreSQL's parse analysis matches `GROUP BY` items before its planner folds them.
    pub settled_groups: Vec<Bound>,
    /// The scalar subqueries the output columns of the grouped `SELECT` being bound wrote, each with its bound form: a `GROUP BY` item writing one the same reads that subquery, as PostgreSQL's parse analysis matches expressions by how they are written.
    pub written_sublinks: Vec<(Expression, Bound)>,
    /// The level of each column reference bound so far, in order: the number of queries around the query whose column it names, as PostgreSQL's parse analysis tells a `Var` of this query from an outer one before its planner pulls subqueries up.
    pub read_levels: Vec<usize>,
    /// Set when the statement casts a value to an `information_schema` domain, which the engine reads as the domain's base type.
    pub domain_casts: bool,
    /// Set when the statement reads a value of an `information_schema` domain, a column of one of its views, which the engine holds as the domain's base type.
    pub domains: bool,
    /// Set when the statement calls `pg_typeof`, which answers a domain's own name where the engine answers its base type's.
    pub types_named: bool,
    /// The collation the statement first names with `COLLATE`: PostgreSQL rejects an expression combining two different explicit collations, which the engine refuses wherever the second one is named.
    pub collation: Option<String>,
}

/// The query around a subquery in an expression: the columns its row holds; when it is grouped, which of the columns its grouped expressions reference are constants pulled up from a one-row `VALUES` or subquery; and the expressions over its columns the subquery has read so far, each read as `Expr::Outer` of its index.
#[derive(Clone, Debug, Default)]
pub(crate) struct OuterScope {
    pub(crate) columns: Vec<ScopeColumn>,
    pub(crate) var_constants: Vec<bool>,
    pub(crate) reads: Vec<Bound>,
}

impl Op {
    /// The values `unnest`, `generate_subscripts` or `_pg_expandarray` answers over `args`, its arguments: an `unnest` its array's elements, a `generate_subscripts` the subscripts of the dimension, reversed when asked, an `_pg_expandarray` its records, none for a NULL argument; none for another call.
    pub(crate) fn array_values(self, args: &[Value]) -> Option<Vec<Value>> {
        Some(match (self, args) {
            (Op::Unnest, [Value::Array(array)]) => array.items.clone(),
            (Op::GenerateSubscripts, [Value::Array(array), Value::Int4(dimension)]) => {
                array.subscripts(*dimension, false)
            }
            (
                Op::GenerateSubscripts,
                [
                    Value::Array(array),
                    Value::Int4(dimension),
                    Value::Bool(reverse),
                ],
            ) => array.subscripts(*dimension, *reverse),
            (Op::ExpandArray, [Value::Array(array)]) => array.expanded(),
            (Op::Unnest | Op::GenerateSubscripts | Op::ExpandArray, _) => Vec::new(),
            _ => return None,
        })
    }
}

impl WindowCall {
    /// This call with each expression it computes from directly replaced with `each` of it.
    pub(crate) fn mapped(&self, each: &dyn Fn(&Bound) -> Bound) -> WindowCall {
        let function: WindowFunction = match &self.function {
            WindowFunction::Aggregate(aggregate) => {
                WindowFunction::Aggregate(Box::new(Aggregate {
                    args: aggregate.args.iter().map(each).collect(),
                    filter: aggregate.filter.as_ref().map(each),
                    ..(**aggregate).clone()
                }))
            }
            other => other.clone(),
        };
        let offset = |bound: &FrameBound| match bound {
            FrameBound::Preceding(offset) => FrameBound::Preceding(each(offset)),
            FrameBound::Following(offset) => FrameBound::Following(each(offset)),
            other => other.clone(),
        };
        let window: &Window = &self.window;
        WindowCall {
            function,
            args: self.args.iter().map(each).collect(),
            window: Window {
                partition: window.partition.iter().map(each).collect(),
                order: window
                    .order
                    .iter()
                    .map(|(expr, descending, nulls_first)| (each(expr), *descending, *nulls_first))
                    .collect(),
                frame: Frame {
                    start: offset(&window.frame.start),
                    end: offset(&window.frame.end),
                    ..window.frame.clone()
                },
            },
        }
    }

    /// The expressions this call computes from directly, in the order PostgreSQL's parse analysis reads them: its arguments and `FILTER`, its partition and order expressions, then its frame offsets.
    pub(crate) fn expressions(&self) -> Vec<&Bound> {
        let mut read: Vec<&Bound> = match &self.function {
            WindowFunction::Aggregate(aggregate) => {
                aggregate.args.iter().chain(&aggregate.filter).collect()
            }
            _ => self.args.iter().collect(),
        };
        read.extend(&self.window.partition);
        read.extend(self.window.order.iter().map(|(expr, ..)| expr));
        for bound in [&self.window.frame.start, &self.window.frame.end] {
            if let FrameBound::Preceding(offset) | FrameBound::Following(offset) = bound {
                read.push(offset);
            }
        }
        read
    }
}

impl Aggregate {
    /// The expressions this aggregate computes: its arguments, `FILTER` and `ORDER BY` expressions, then the comparisons it orders and matches them by.
    pub(crate) fn expressions(&self) -> Vec<&Bound> {
        let mut read: Vec<&Bound> = self.args.iter().collect();
        read.extend(&self.filter);
        read.extend(&self.order_exprs);
        read.extend(self.comparisons.iter().map(|each| &each.less));
        read.extend(self.order.iter().map(|key| &key.comparison.less));
        read
    }
}

impl Bound {
    /// This expression with each column it reads moved to `moved(index)`, as a pulled-up subquery's expressions read the joined row.
    pub(crate) fn reindexed(&self, moved: &dyn Fn(usize) -> usize) -> Bound {
        match self.expr {
            Expr::Column(index) => Bound {
                expr: Expr::Column(moved(index)),
                sql_type: self.sql_type,
            },
            _ => self.mapped(&|child| child.reindexed(moved)),
        }
    }

    /// This expression with each expression it computes from directly replaced with `each` of it.
    pub(crate) fn mapped(&self, each: &dyn Fn(&Bound) -> Bound) -> Bound {
        let boxed = |bound: &Bound| Box::new(each(bound));
        let expr: Expr = match &self.expr {
            Expr::Column(_) | Expr::Constant(_) | Expr::Parameter(_) | Expr::Outer(_) => {
                self.expr.clone()
            }
            Expr::Cast(input) => Expr::Cast(boxed(input)),
            Expr::Not(input) => Expr::Not(boxed(input)),
            Expr::IsNull(input, negated) => Expr::IsNull(boxed(input), *negated),
            Expr::IsTruth(input, truth, negated) => Expr::IsTruth(boxed(input), *truth, *negated),
            Expr::NotDistinct(input, negated) => Expr::NotDistinct(boxed(input), *negated),
            Expr::NullIf(input) => Expr::NullIf(boxed(input)),
            Expr::And(left, right) => Expr::And(boxed(left), boxed(right)),
            Expr::Or(left, right) => Expr::Or(boxed(left), boxed(right)),
            Expr::Call(op, args) => Expr::Call(*op, args.iter().map(each).collect()),
            Expr::InList(args, negated) => Expr::InList(args.iter().map(each).collect(), *negated),
            Expr::Coalesce(args) => Expr::Coalesce(args.iter().map(each).collect()),
            Expr::Extreme(greatest, args) => {
                Expr::Extreme(*greatest, args.iter().map(each).collect())
            }
            Expr::Case(branches, otherwise) => Expr::Case(
                branches
                    .iter()
                    .map(|(condition, result)| (each(condition), each(result)))
                    .collect(),
                otherwise.as_deref().map(boxed),
            ),
            Expr::Sublink(sublink) => Expr::Sublink(Box::new(Sublink {
                left: sublink.left.as_ref().map(each),
                args: sublink.args.iter().map(each).collect(),
                ..(**sublink).clone()
            })),
            Expr::Aggregate(aggregate) => Expr::Aggregate(Box::new(Aggregate {
                args: aggregate.args.iter().map(each).collect(),
                filter: aggregate.filter.as_ref().map(each),
                order_exprs: aggregate.order_exprs.iter().map(each).collect(),
                ..(**aggregate).clone()
            })),
            Expr::Window(call) => Expr::Window(Box::new(call.mapped(each))),
            Expr::External(function, args) => {
                Expr::External(function.clone(), args.iter().map(each).collect())
            }
            Expr::ArrayCompare(compare) => Expr::ArrayCompare(Box::new(ArrayCompare {
                left: each(&compare.left),
                array: each(&compare.array),
                ..(**compare).clone()
            })),
        };
        Bound {
            expr,
            sql_type: self.sql_type,
        }
    }

    /// The column this condition pins to one value: `column = value`, either way round, of a plain column and an expression reading no column of the query, neither volatile, such as `c.oid = a.attcollation` in a subquery correlated to `a`.
    pub(crate) fn pinned_column(&self) -> Option<usize> {
        let Expr::Call(Op::Equal, args) = &self.expr else {
            return None;
        };
        let [left, right] = args.as_slice() else {
            return None;
        };
        if left.volatile() || right.volatile() {
            return None;
        }
        match (&left.expr, &right.expr) {
            (Expr::Column(index), _) if right.columns().is_empty() => Some(*index),
            (_, Expr::Column(index)) if left.columns().is_empty() => Some(*index),
            _ => None,
        }
    }

    /// The row columns this expression reads.
    pub(crate) fn columns(&self) -> Vec<usize> {
        self.descendants()
            .iter()
            .filter_map(|each| match each.expr {
                Expr::Column(index) => Some(index),
                _ => None,
            })
            .collect()
    }

    /// Whether this expression calls a volatile function, `clock_timestamp`, which PostgreSQL never pulls up, folds or drops.
    pub(crate) fn volatile(&self) -> bool {
        self.descendants()
            .iter()
            .any(|each| matches!(each.expr, Expr::Call(Op::ClockTimestamp, _)))
    }

    /// The expressions this one computes from directly.
    pub(crate) fn children(&self) -> Vec<&Bound> {
        match &self.expr {
            Expr::Constant(_) | Expr::Parameter(_) | Expr::Column(_) | Expr::Outer(_) => Vec::new(),
            Expr::Cast(input)
            | Expr::Not(input)
            | Expr::IsNull(input, _)
            | Expr::IsTruth(input, ..)
            | Expr::NotDistinct(input, _)
            | Expr::NullIf(input) => vec![&**input],
            Expr::And(left, right) | Expr::Or(left, right) => vec![&**left, &**right],
            Expr::ArrayCompare(compare) => vec![&compare.left, &compare.array],
            Expr::Call(_, args)
            | Expr::External(_, args)
            | Expr::InList(args, _)
            | Expr::Coalesce(args)
            | Expr::Extreme(_, args) => args.iter().collect(),
            Expr::Case(branches, otherwise) => branches
                .iter()
                .flat_map(|(condition, result)| [condition, result])
                .chain(otherwise.as_deref())
                .collect(),
            Expr::Aggregate(aggregate) => aggregate
                .args
                .iter()
                .chain(&aggregate.filter)
                .chain(&aggregate.order_exprs)
                .collect(),
            Expr::Sublink(sublink) => sublink.left.iter().chain(&sublink.args).collect(),
            Expr::Window(call) => call.expressions(),
        }
    }

    /// Every expression of this one, itself first.
    pub(crate) fn descendants(&self) -> Vec<&Bound> {
        std::iter::once(self)
            .chain(self.children().into_iter().flat_map(Bound::descendants))
            .collect()
    }

    /// When this join condition is an equality a hash join may key on: an expression over the first `left_width` columns of the joined row equal to one over the rest, of one `HashClass`, neither reading a subquery, an outer query's column, an aggregate or a window, nor computing anything volatile. The two expressions, the second over the right side's own columns.
    pub(crate) fn hash_sides(&self, left_width: usize) -> Option<(Bound, Bound)> {
        let Expr::Call(Op::Equal, args) = &self.expr else {
            return None;
        };
        let [one, other] = args.as_slice() else {
            return None;
        };
        if HashClass::of(one.sql_type.pg_type)? != HashClass::of(other.sql_type.pg_type)? {
            return None;
        }
        let plain = |bound: &Bound| {
            !bound.volatile()
                && !bound.descendants().into_iter().any(|each| {
                    matches!(
                        each.expr,
                        Expr::Sublink(_) | Expr::Outer(_) | Expr::Aggregate(_) | Expr::Window(_)
                    )
                })
        };
        let left_side = |bound: &Bound| -> Option<bool> {
            let columns: Vec<usize> = bound.columns();
            let left: bool = *columns.first()? < left_width;
            columns
                .iter()
                .all(|column| (*column < left_width) == left)
                .then_some(left)
        };
        if !(plain(one) && plain(other)) {
            return None;
        }
        let (left, right) = match (left_side(one)?, left_side(other)?) {
            (true, false) => (one, other),
            (false, true) => (other, one),
            _ => return None,
        };
        Some((left.clone(), right.reindexed(&|column| column - left_width)))
    }
}

/// The types whose equal values the engine holds as equal `Value`s, once integers are widened to `bigint`, so a hash join keyed on their values finds every row an equality of two of one class holds for: the integers, `oid`, the texts, which compare in the C collation, `boolean`, `"char"`, `date`, `timestamp` and `timestamp with time zone`. `numeric`, the floats, `character` and `interval` hold equal values apart, as `1.0` and `1.00`, `-0` and `0`, trailing spaces or `1 day` and `24 hours`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HashClass {
    Integer,
    Oid,
    Text,
    Bool,
    Char,
    Date,
    Timestamp,
    TimestampTz,
}

impl HashClass {
    /// The class of `pg_type`; none for a type a hash join does not key on.
    pub(crate) fn of(pg_type: PgType) -> Option<HashClass> {
        match pg_type {
            PgType::Int2 | PgType::Int4 | PgType::Int8 => Some(HashClass::Integer),
            PgType::Oid => Some(HashClass::Oid),
            PgType::Text | PgType::Varchar | PgType::Name => Some(HashClass::Text),
            PgType::Bool => Some(HashClass::Bool),
            PgType::Char => Some(HashClass::Char),
            PgType::Date => Some(HashClass::Date),
            PgType::Timestamp => Some(HashClass::Timestamp),
            PgType::TimestampTz => Some(HashClass::TimestampTz),
            _ => None,
        }
    }
}

impl Plan {
    /// The output columns and input of the `SELECT` this plan computes, beneath its sort, `DISTINCT` and limits, and beneath the projection cutting back the columns its `ORDER BY` added when `trimmed`; none for another plan.
    pub(crate) fn select_mut(&mut self, trimmed: bool) -> Option<(&mut Vec<Bound>, &mut Plan)> {
        match (self, trimmed) {
            (Plan::Project(input, _), true) => input.select_mut(false),
            (Plan::Limit(input, ..) | Plan::Unique(input, _) | Plan::Sort(input, _), false) => {
                input.select_mut(false)
            }
            (Plan::Project(input, targets), false) => Some((targets, input)),
            _ => None,
        }
    }

    /// The input of the `SELECT` this plan computes, found as `select_mut` finds it.
    fn select_input(&self, trimmed: bool) -> Option<&Plan> {
        match (self, trimmed) {
            (Plan::Project(input, _), true) => input.select_input(false),
            (Plan::Limit(input, ..) | Plan::Unique(input, _) | Plan::Sort(input, _), false) => {
                input.select_input(false)
            }
            (Plan::Project(input, _), false) => Some(input),
            _ => None,
        }
    }

    /// The subqueries planned apart among the relations this plan joins, in their order, each with the condition lists that may prove it empty.
    fn apart(&self) -> Vec<(&BoundQuery, &Vec<Vec<Bound>>)> {
        match self {
            Plan::Product(left, right) => [left.apart(), right.apart()].concat(),
            Plan::OuterJoin(_, left, right, _) => [left.side_apart(), right.side_apart()].concat(),
            Plan::Filter(input, _) | Plan::Gate(input, _) | Plan::Aggregate(input, ..) => {
                input.apart()
            }
            Plan::Window(input, _) => input.side_apart(),
            Plan::SetExpand(expansion) => expansion.input.apart(),
            Plan::Subquery(query, excluded_by) => vec![(&**query, excluded_by)],
            _ => Vec::new(),
        }
    }

    /// The subqueries planned apart an outer join's side joins, beneath the projection of the columns it reads.
    fn side_apart(&self) -> Vec<(&BoundQuery, &Vec<Vec<Bound>>)> {
        match self {
            Plan::Project(input, _) => input.apart(),
            other => other.apart(),
        }
    }

    /// How many columns each row of this plan has.
    pub(crate) fn width(&self) -> usize {
        match self {
            Plan::OneRow => 0,
            Plan::Table(table) => table.columns.len(),
            Plan::Values(rows) => rows.first().map_or(0, Vec::len),
            Plan::Product(left, right) | Plan::OuterJoin(_, left, right, _) => {
                left.width() + right.width()
            }
            Plan::Filter(input, _)
            | Plan::Gate(input, _)
            | Plan::Sort(input, _)
            | Plan::Limit(input, ..)
            | Plan::Unique(input, _)
            | Plan::SetOperation(_, input, ..) => input.width(),
            Plan::Project(_, targets) => targets.len(),
            Plan::Subquery(query, _) => query.types.len(),
            Plan::Aggregate(_, groups, _, aggregates) => groups.len() + aggregates.len(),
            Plan::Window(input, clause) => input.width() + clause.calls.len(),
            Plan::FunctionScan(scan) => 1 + usize::from(scan.ordinality),
            Plan::RecursiveUnion(union) => union.types.len(),
            Plan::WorkTable(_, types) => types.len(),
            Plan::MetricScan(scan) => scan.view.columns.len(),
            Plan::SetExpand(expansion) => expansion.input.width() + expansion.calls.len(),
        }
    }

    /// The most rows the plan can answer: a comma join's the product of its inputs'.
    pub(crate) fn row_bound(&self) -> usize {
        match self {
            Plan::OneRow => 1,
            Plan::Table(table) => table.rows.len(),
            Plan::Values(rows) => rows.len(),
            Plan::FunctionScan(scan) => scan.rows,
            Plan::MetricScan(_) | Plan::RecursiveUnion(_) | Plan::WorkTable(..) => usize::MAX,
            Plan::SetExpand(expansion) => {
                expansion.input.row_bound().saturating_mul(expansion.rows)
            }
            Plan::Filter(input, quals) => match &**input {
                Plan::Table(table) => quals
                    .iter()
                    .filter_map(Bound::pinned_column)
                    .map(|column| table.most_sharing_one_value(column))
                    .fold(table.rows.len(), usize::min),
                _ => input.row_bound(),
            },
            Plan::Gate(input, _)
            | Plan::Project(input, _)
            | Plan::Sort(input, _)
            | Plan::Limit(input, ..)
            | Plan::Unique(input, _)
            | Plan::Window(input, _) => input.row_bound(),
            Plan::SetOperation(_, left, right, _) => {
                left.row_bound().saturating_add(right.row_bound())
            }
            Plan::Product(left, right) => left.row_bound().saturating_mul(right.row_bound()),
            Plan::OuterJoin(_, left, right, _) => left
                .row_bound()
                .max(1)
                .saturating_mul(right.row_bound().max(1)),
            Plan::Subquery(query, _) => query.plan.row_bound(),
            Plan::Aggregate(input, groups, ..) => match groups.is_empty() {
                true => 1,
                false => input.row_bound(),
            },
        }
    }

    /// Every expression this plan computes, at every step, each with the expressions inside it.
    pub(crate) fn expressions(&self) -> Vec<&Bound> {
        let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = self.parts();
        own.into_iter()
            .flat_map(Bound::descendants)
            .chain(inputs.into_iter().flat_map(Plan::expressions))
            .collect()
    }

    /// The plans this plan's own step reads rows from, to change.
    pub(crate) fn inputs_mut(&mut self) -> Vec<&mut Plan> {
        match self {
            Plan::OneRow
            | Plan::Table(_)
            | Plan::Values(_)
            | Plan::FunctionScan(_)
            | Plan::MetricScan(_)
            | Plan::WorkTable(..) => Vec::new(),
            Plan::Filter(input, _)
            | Plan::Gate(input, _)
            | Plan::Project(input, _)
            | Plan::Sort(input, _)
            | Plan::Limit(input, ..)
            | Plan::Unique(input, _)
            | Plan::Window(input, _)
            | Plan::Aggregate(input, ..) => vec![&mut **input],
            Plan::Product(left, right)
            | Plan::OuterJoin(_, left, right, _)
            | Plan::SetOperation(_, left, right, _) => vec![&mut **left, &mut **right],
            Plan::Subquery(query, _) => vec![&mut query.plan],
            Plan::SetExpand(expansion) => vec![&mut expansion.input],
            Plan::RecursiveUnion(union) => vec![&mut union.non_recursive, &mut union.recursive],
        }
    }

    /// The expressions this plan's own step computes, a function call that cannot fail as its arguments, and the plans it reads rows from.
    pub(crate) fn parts(&self) -> (Vec<&Bound>, Vec<&Plan>) {
        match self {
            Plan::OneRow | Plan::Table(_) | Plan::MetricScan(_) | Plan::WorkTable(..) => {
                (Vec::new(), Vec::new())
            }
            Plan::RecursiveUnion(union) => (
                union.comparisons.iter().map(|each| &each.less).collect(),
                vec![&union.non_recursive, &union.recursive],
            ),
            Plan::FunctionScan(scan) => match scan.fails {
                true => (vec![&scan.call], Vec::new()),
                false => (scan.call.children(), Vec::new()),
            },
            Plan::SetExpand(expansion) => match expansion.fails {
                true => (expansion.calls.iter().collect(), vec![&expansion.input]),
                false => (
                    expansion.calls.iter().flat_map(Bound::children).collect(),
                    vec![&expansion.input],
                ),
            },
            Plan::Filter(input, quals) | Plan::Gate(input, quals) => {
                (quals.iter().collect(), vec![&**input])
            }
            Plan::Values(rows) => (rows.iter().flatten().collect(), Vec::new()),
            Plan::Project(input, targets) => (targets.iter().collect(), vec![&**input]),
            Plan::Sort(input, keys) => (
                keys.iter().map(|key| &key.comparison.less).collect(),
                vec![&**input],
            ),
            Plan::Limit(input, offset, count) => {
                (offset.iter().chain(count).collect(), vec![&**input])
            }
            Plan::Unique(input, comparisons) => (
                comparisons.iter().map(|each| &each.less).collect(),
                vec![&**input],
            ),
            Plan::SetOperation(_, left, right, comparisons) => (
                comparisons.iter().map(|each| &each.less).collect(),
                vec![&**left, &**right],
            ),
            Plan::Product(left, right) => (Vec::new(), vec![&**left, &**right]),
            Plan::Subquery(query, _) => (Vec::new(), vec![&query.plan]),
            Plan::OuterJoin(_, left, right, on) => (on.iter().collect(), vec![&**left, &**right]),
            Plan::Aggregate(input, groups, comparisons, aggregates) => (
                groups
                    .iter()
                    .chain(comparisons.iter().map(|each| &each.less))
                    .chain(aggregates.iter().flat_map(Aggregate::expressions))
                    .collect(),
                vec![&**input],
            ),
            Plan::Window(input, clause) => (
                clause
                    .partition
                    .iter()
                    .chain(&clause.order)
                    .map(|key| &key.comparison.less)
                    .chain(clause.calls.iter().flat_map(WindowCall::expressions))
                    .collect(),
                vec![&**input],
            ),
        }
    }
}

impl BoundQuery {
    /// The folds PostgreSQL's planner makes for this query, in its order: its own, then those of each subquery it plans apart, each skipped when that subquery's conditions prove it empty.
    pub(crate) fn ordered_folds(&self) -> Vec<Fold> {
        let mut folds: Vec<Fold> = self.folds.clone().ordered();
        let apart = self
            .plan
            .select_input(self.trimmed)
            .map(Plan::apart)
            .unwrap_or_default();
        for (query, excluded_by) in apart {
            folds.extend(query.ordered_folds().into_iter().map(|mut fold| {
                if !excluded_by.is_empty() {
                    fold.excluded_by.push(excluded_by.clone());
                }
                fold
            }));
        }
        folds
    }
}

impl QueryFolds {
    /// The folds in the order PostgreSQL's planner makes them.
    pub(crate) fn ordered(self) -> Vec<Fold> {
        let list = |exprs: Vec<Bound>| Fold {
            exprs,
            conjunction: false,
            excluded_by: Vec::new(),
        };
        let mut folds: Vec<Fold> = self.first;
        folds.push(list(self.targets));
        folds.extend(self.quals.into_iter().map(|exprs| Fold {
            exprs,
            conjunction: true,
            excluded_by: Vec::new(),
        }));
        folds.push(list(self.limits));
        folds.extend(self.values.into_iter().map(list));
        folds.extend(self.last);
        folds
    }
}
