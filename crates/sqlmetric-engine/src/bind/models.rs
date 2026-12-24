//! A statement bound to PostgreSQL 17's types: each expression with its type, each operator and function call resolved to what computes it.

use std::sync::Arc;

use crate::execute::models::Table;
use crate::execute::types::Relations;
use crate::values::models::{PgType, Session, SqlType, Value};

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

/// A bound statement: its query, the types its parameters take, and the index of the first it reads.
#[derive(Clone, Debug)]
pub(crate) struct BoundSelect {
    pub(crate) query: BoundQuery,
    pub(crate) parameters: Vec<PgType>,
    pub(crate) first_parameter: Option<usize>,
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
    /// The rows whose condition is true.
    Filter(Box<Plan>, Bound),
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
}

/// A sort key: how its column compares, and whether it sorts descending and puts NULLs first.
#[derive(Clone, Debug)]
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

/// A column a query's expressions can read: the relation it belongs to, by its alias, its name and type, and its index in the row.
#[derive(Clone, Debug)]
pub(crate) struct ScopeColumn {
    pub(crate) relation: Option<String>,
    pub(crate) name: String,
    pub(crate) sql_type: SqlType,
    /// Whether the engine reads the column: false for a column of a type it does not compute with, whose `sql_type` is a stand-in.
    pub(crate) readable: bool,
}

/// A common table expression a query can read: its name and bound query.
#[derive(Clone, Debug)]
pub(crate) struct NamedQuery {
    pub(crate) name: String,
    pub(crate) query: BoundQuery,
}

/// A bound query: its columns' names and types, and the plan computing its rows.
#[derive(Clone, Debug)]
pub(crate) struct BoundQuery {
    pub(crate) names: Vec<String>,
    pub(crate) types: Vec<SqlType>,
    pub(crate) plan: Plan,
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
}

impl Bound {
    /// The expressions this one computes from directly.
    pub(crate) fn children(&self) -> Vec<&Bound> {
        match &self.expr {
            Expr::Constant(_) | Expr::Parameter(_) | Expr::Column(_) => Vec::new(),
            Expr::Cast(input)
            | Expr::Not(input)
            | Expr::IsNull(input, _)
            | Expr::IsTruth(input, ..)
            | Expr::NotDistinct(input, _)
            | Expr::NullIf(input) => vec![&**input],
            Expr::And(left, right) | Expr::Or(left, right) => vec![&**left, &**right],
            Expr::Call(_, args)
            | Expr::InList(args, _)
            | Expr::Coalesce(args)
            | Expr::Extreme(_, args) => args.iter().collect(),
            Expr::Case(branches, otherwise) => branches
                .iter()
                .flat_map(|(condition, result)| [condition, result])
                .chain(otherwise.as_deref())
                .collect(),
        }
    }

    /// Every expression of this one, itself first.
    pub(crate) fn descendants(&self) -> Vec<&Bound> {
        std::iter::once(self)
            .chain(self.children().into_iter().flat_map(Bound::descendants))
            .collect()
    }
}

impl Plan {
    /// Every expression this plan computes, at every step, each with the expressions inside it.
    pub(crate) fn expressions(&self) -> Vec<&Bound> {
        let (own, inputs): (Vec<&Bound>, Vec<&Plan>) = match self {
            Plan::OneRow | Plan::Table(_) => (Vec::new(), Vec::new()),
            Plan::Values(rows) => (rows.iter().flatten().collect(), Vec::new()),
            Plan::Filter(input, condition) => (vec![condition], vec![&**input]),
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
        };
        own.into_iter()
            .flat_map(Bound::descendants)
            .chain(inputs.into_iter().flat_map(Plan::expressions))
            .collect()
    }
}
