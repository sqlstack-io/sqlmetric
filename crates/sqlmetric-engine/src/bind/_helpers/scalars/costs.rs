//! What PostgreSQL 17's planner weighs about an expression: whether computing it can fail, and what `cost_qual_eval` charges for it as a condition, which orders a qual list: each operator or function call costs its `procost`, 1 for every function the engine computes; a cast through text costs its input and output functions; a cast between binary-compatible types, a constant, a column and `AND`, `OR`, `NOT`, `CASE`, `COALESCE` and the `IS` tests cost nothing; `GREATEST` and `LEAST` cost one call; `IN` over constants costs half a comparison per item, or two calls once its list is long enough to hash; a correlated subquery costs more than any of these. Costs are counted in halves of a call.

use sqlbabel_convert::patterns::main::are_match_pattern::are_match_pattern;

use crate::bind::_helpers::scalars::reg_types::reg_kind;
use crate::bind::main::foldable::foldable;
use crate::bind::models::{
    Aggregate, AggregateFunction, Bound, BoundQuery, Expr, Op, Plan, Sublink, SublinkKind,
};
use crate::constants::MIN_HASHED_IN_ITEMS;
use crate::values::models::{PgType, Value};

/// One call, in halves.
const CALL: u32 = 2;

/// What a correlated subquery costs as a condition: its plan's cost on each call, which PostgreSQL's `cost_subplan` charges and which always passes a condition made only of operators and functions, so it is computed after them.
const SUBPLAN: u32 = 1 << 20;

/// Whether `bound` reads no column, so PostgreSQL folds it to a constant before costing it, or reads only a subquery's answer, which it computes once.
fn folded(bound: &Bound) -> bool {
    bound.columns().is_empty() && !bound.volatile()
}

/// The cost of casting a value of `from` to `to`: none between `integer` and `oid`, between text and `character varying`, which share their values, or for an untyped literal, which is read when parsed; two calls through text; one for a cast function.
fn cast_cost(from: PgType, to: PgType) -> u32 {
    match (from, to) {
        (PgType::Unknown, _)
        | (PgType::Int4, PgType::Oid)
        | (PgType::Oid, PgType::Int4)
        | (PgType::Text, PgType::Varchar)
        | (PgType::Varchar, PgType::Text) => 0,
        (from, PgType::Oid | PgType::Int4) if reg_kind(from).is_some() => 0,
        (PgType::Text | PgType::Name | PgType::Varchar, PgType::Name | PgType::Char)
        | (PgType::Name | PgType::Char | PgType::Bool, PgType::Text | PgType::Varchar)
        | (PgType::Bpchar, PgType::Text | PgType::Varchar | PgType::Name)
        | (PgType::Text | PgType::Varchar, PgType::Bpchar) => CALL,
        (PgType::Text | PgType::Name | PgType::Varchar | PgType::Bpchar, _)
        | (_, PgType::Text | PgType::Varchar | PgType::Bpchar) => 2 * CALL,
        _ => CALL,
    }
}

/// The cost of `bound`, a condition or part of one, in halves of a call; a catalog function the caller computes costs one call, as `pg_proc` records each, but an oid read as a reg type, and a reg type read as an `oid` or `integer`, cost nothing, as PostgreSQL relabels them.
pub(crate) fn qual_cost(bound: &Bound) -> u32 {
    if folded(bound) {
        return 0;
    }
    let own: u32 = match &bound.expr {
        Expr::External(_, args)
            if reg_kind(bound.sql_type.pg_type).is_some()
                && matches!(args.as_slice(), [arg] if arg.sql_type.pg_type == PgType::Oid) =>
        {
            0
        }
        Expr::External(function, _) => function.0.calls() * CALL,
        Expr::Call(..) | Expr::Extreme(..) => CALL,
        Expr::Cast(input) => cast_cost(input.sql_type.pg_type, bound.sql_type.pg_type),
        Expr::InList(items, _) => return in_list_cost(items),
        Expr::Aggregate(_) => return 0,
        Expr::Sublink(sublink) if !sublink.args.is_empty() => SUBPLAN,
        _ => 0,
    };
    own + bound.children().into_iter().map(qual_cost).sum::<u32>()
}

/// The cost of `left IN (items)`, each item the `=` call of `left` and one listed value: the constant values as one array compared half of them on average, or hashed at two calls once there are enough of them; each value reading a column as its own call.
fn in_list_cost(items: &[Bound]) -> u32 {
    let listed: Vec<&Bound> = items
        .iter()
        .filter_map(|item| match &item.expr {
            Expr::Call(_, args) => match args.as_slice() {
                [_, value] => Some(value),
                _ => None,
            },
            _ => None,
        })
        .collect();
    let left: u32 = match items.first().map(|item| &item.expr) {
        Some(Expr::Call(_, args)) if !args.is_empty() => qual_cost(&args[0]),
        _ => 0,
    };
    let constants: u32 =
        u32::try_from(listed.iter().filter(|value| folded(value)).count()).unwrap_or(u32::MAX);
    let columns: u32 = listed
        .iter()
        .filter(|value| !folded(value))
        .map(|value| CALL + qual_cost(value))
        .sum();
    let array: u32 = match constants {
        0 => 0,
        1 => CALL,
        many if many >= MIN_HASHED_IN_ITEMS => 2 * CALL,
        many => many,
    };
    left + array + columns
}

/// Whether computing `bound` over some row can raise an error, so the order PostgreSQL's planner reads rows in decides whether and which error it raises: division, integer and float arithmetic that can overflow, casts that can reject or overflow their input, and functions that refuse some arguments. A part PostgreSQL's planner folds counts as unable to fail, since folding already raised its error.
pub(crate) fn fallible(bound: &Bound) -> bool {
    fallible_over(bound, &[])
}

/// Whether computing `bound`, as `fallible` says, can raise an error over a row whose integer columns each take values within its entry of `spans`, as `column_spans` bounds a plan's; a column past them may take any value of its type.
pub(crate) fn fallible_over(bound: &Bound, spans: &[Option<(i128, i128)>]) -> bool {
    if foldable(bound) {
        return false;
    }
    own_fallible_over(bound, spans)
        || bound
            .children()
            .into_iter()
            .any(|child: &Bound| fallible_over(child, spans))
}

/// Whether the part of a query's folds PostgreSQL's planner computes can raise an error: an expression it folds whose own step can fail.
pub(crate) fn folds_can_fail(query: &BoundQuery) -> bool {
    let folded: Vec<Bound> = query
        .ordered_folds()
        .into_iter()
        .flat_map(|fold| fold.exprs)
        .collect();
    folded
        .iter()
        .flat_map(Bound::descendants)
        .any(|each| foldable(each) && own_fallible(each))
}

/// Whether some subquery in `query`, at any depth, holds folds that can fail where the query's folds never reach it, so the engine would not raise the error PostgreSQL's planner raises when it plans that subquery.
pub(crate) fn unreached_failing_folds(query: &BoundQuery) -> bool {
    let reached: Vec<usize> = reached_sublinks(query);
    sublinks_in(&query.plan)
        .into_iter()
        .any(|sublink| !reached.contains(&sublink.slot) && folds_can_fail(&sublink.query))
}

/// The slots of the subqueries `query`'s folds reach, and those their queries' folds reach in turn.
fn reached_sublinks(query: &BoundQuery) -> Vec<usize> {
    let mut reached: Vec<usize> = Vec::new();
    for fold in query.ordered_folds() {
        for each in fold.exprs.iter().flat_map(Bound::descendants) {
            if let Expr::Sublink(sublink) = &each.expr {
                reached.push(sublink.slot);
                reached.extend(reached_sublinks(&sublink.query));
            }
        }
    }
    reached
}

/// Every subquery in an expression of `plan`, and those inside their queries.
fn sublinks_in(plan: &Plan) -> Vec<&Sublink> {
    let mut found: Vec<&Sublink> = Vec::new();
    for each in plan.expressions() {
        if let Expr::Sublink(sublink) = &each.expr {
            found.push(sublink);
            found.extend(sublinks_in(&sublink.query.plan));
        }
    }
    found
}

/// Whether `aggregate`'s transition can raise an error as it reads a row, as a float or interval sum, average, variance or deviation overflows, or `array_agg` meets an array it cannot stack.
pub(crate) fn transition_can_fail(aggregate: &Aggregate) -> bool {
    let types: Vec<PgType> = aggregate
        .args
        .iter()
        .map(|arg| arg.sql_type.pg_type)
        .collect();
    matches!(
        aggregate.function,
        AggregateFunction::Sum | AggregateFunction::Avg
    ) && types
        .iter()
        .any(|each| matches!(each, PgType::Float4 | PgType::Float8 | PgType::Interval))
        || aggregate.function == AggregateFunction::ArrayAgg
            && types.iter().any(|each| matches!(each, PgType::Array(_)))
        || matches!(
            aggregate.function,
            AggregateFunction::VarSamp
                | AggregateFunction::VarPop
                | AggregateFunction::StddevSamp
                | AggregateFunction::StddevPop
        ) && types
            .iter()
            .any(|each| matches!(each, PgType::Float4 | PgType::Float8))
}

/// Whether a piece of `bound` PostgreSQL's planner folds can raise an error.
pub(crate) fn fold_can_fail(bound: &Bound) -> bool {
    bound
        .descendants()
        .iter()
        .any(|each| foldable(each) && own_fallible(each))
}

/// Whether `bound`'s own step, its parts aside, can raise an error; a subquery can when computing its rows can, and a scalar one when it may have more than one row.
pub(crate) fn own_fallible(bound: &Bound) -> bool {
    own_fallible_over(bound, &[])
}

/// Whether `bound`'s own step can raise an error, as `own_fallible` says, over a row whose integer columns take values within `spans`.
fn own_fallible_over(bound: &Bound, spans: &[Option<(i128, i128)>]) -> bool {
    match &bound.expr {
        Expr::Cast(input) => {
            input.sql_type != bound.sql_type
                && !((bound.sql_type.typmod < 0
                    || matches!(bound.sql_type.pg_type, PgType::Varchar | PgType::Bpchar))
                    && widening(input.sql_type.pg_type, bound.sql_type.pg_type))
        }
        Expr::Call(op @ (Op::Divide | Op::Remainder), args) if safe_divisor(*op, args) => false,
        Expr::Call(Op::GenerateSeries, args) if safe_series(args) => false,
        Expr::Call(op @ (Op::RegexMatch | Op::RegexIMatch), args) => !matches!(
            args.as_slice(),
            [_, Bound { expr: Expr::Constant(Value::Text(pattern)), .. }]
                if are_match_pattern(pattern, *op == Op::RegexIMatch).is_ok()
        ),
        Expr::Call(op @ (Op::Add | Op::Subtract | Op::Multiply), args)
            if bounded_arithmetic(*op, args, bound.sql_type.pg_type, spans) =>
        {
            false
        }
        Expr::Call(op, args) => {
            let exact = args
                .iter()
                .all(|arg| arg.sql_type.pg_type == PgType::Numeric);
            match op {
                Op::Add | Op::Subtract | Op::Multiply => !exact,
                Op::Negate | Op::Abs => args.iter().any(|arg| {
                    matches!(
                        arg.sql_type.pg_type,
                        PgType::Int2 | PgType::Int4 | PgType::Int8
                    )
                }),
                Op::Equal
                | Op::NotEqual
                | Op::Less
                | Op::LessEqual
                | Op::Greater
                | Op::GreaterEqual
                | Op::Identity
                | Op::Sign
                | Op::Ceil
                | Op::Floor
                | Op::Cbrt
                | Op::BitAnd
                | Op::BitOr
                | Op::BitXor
                | Op::BitNot
                | Op::Now
                | Op::CurrentDate
                | Op::LocalTimestamp
                | Op::LocalTime
                | Op::CurrentTime
                | Op::StatementTimestamp
                | Op::ClockTimestamp
                | Op::IsFinite
                | Op::TextConcat
                | Op::Concat
                | Op::ConcatWs
                | Op::Length
                | Op::OctetLength
                | Op::Upper
                | Op::Lower
                | Op::Initcap
                | Op::Position
                | Op::Replace
                | Op::Left
                | Op::Right
                | Op::Btrim
                | Op::Ltrim
                | Op::Rtrim
                | Op::Reverse
                | Op::Md5
                | Op::Ascii
                | Op::ToHex
                | Op::QuoteLiteral
                | Op::QuoteNullable
                | Op::StartsWith
                | Op::Like
                | Op::ILike
                | Op::Subscript
                | Op::Slice(_)
                | Op::ArrayLower
                | Op::ArrayUpper
                | Op::ArrayLength
                | Op::ArrayNdims
                | Op::Cardinality
                | Op::ArrayToString
                | Op::StringToArray
                | Op::Unnest
                | Op::GenerateSubscripts
                | Op::ExpandArray
                | Op::RecordField => false,
                Op::MakeArray | Op::MakeRow => false,
                _ => true,
            }
        }
        Expr::External(function, _) => function.0.can_fail(),
        Expr::Aggregate(aggregate) => transition_can_fail(aggregate),
        Expr::Sublink(sublink) => {
            (sublink.kind == SublinkKind::Scalar && sublink.query.plan.row_bound() > 1)
                || (sublink.kind == SublinkKind::Array
                    && sublink
                        .query
                        .types
                        .first()
                        .is_some_and(|column| matches!(column.pg_type, PgType::Array(_))))
                || sublink.test.as_ref().is_some_and(fallible)
                || sublink.query.plan.expressions().into_iter().any(fallible)
        }
        _ => false,
    }
}

/// Whether a `generate_series` over `args` is one PostgreSQL computes without error for any bounds: an integer series stepping by 1 or by a nonzero constant, which stops before it would overflow; only a zero step raises an error. A series past `MAX_SERIES_VALUES` values is the engine's own limit, which refuses the statement rather than answering it wrongly.
fn safe_series(args: &[Bound]) -> bool {
    let integer = |bound: &Bound| {
        matches!(
            bound.sql_type.pg_type,
            PgType::Int2 | PgType::Int4 | PgType::Int8
        )
    };
    args.iter().all(integer)
        && match args {
            [_, _] => true,
            [_, _, step] => matches!(
                step.expr,
                Expr::Constant(Value::Int2(1..) | Value::Int2(..=-1))
                    | Expr::Constant(Value::Int4(1..) | Value::Int4(..=-1))
                    | Expr::Constant(Value::Int8(1..) | Value::Int8(..=-1))
            ),
            _ => false,
        }
}

/// Whether `op`, an integer division or remainder over `args`, has a constant divisor it cannot fail with: any but zero for a remainder, which PostgreSQL answers 0 for -1, and any but zero and -1 for a division, which overflows for the type's minimum divided by -1.
fn safe_divisor(op: Op, args: &[Bound]) -> bool {
    let integer = |bound: &Bound| {
        matches!(
            bound.sql_type.pg_type,
            PgType::Int2 | PgType::Int4 | PgType::Int8
        )
    };
    let divisor: Option<i64> = match args {
        [dividend, divisor] if integer(dividend) && integer(divisor) => match divisor.expr {
            Expr::Constant(Value::Int2(value)) => Some(i64::from(value)),
            Expr::Constant(Value::Int4(value)) => Some(i64::from(value)),
            Expr::Constant(Value::Int8(value)) => Some(value),
            _ => None,
        },
        _ => None,
    };
    match (op, divisor) {
        (Op::Remainder, Some(divisor)) => divisor != 0,
        (Op::Divide, Some(divisor)) => divisor != 0 && divisor != -1,
        _ => false,
    }
}

/// The least and greatest value `bound` can take when it is an integer, over a row whose integer columns take values within `spans`: a constant's own value, a widening cast's input's range, a column's entry of `spans`, else its type's range; none for another type.
fn integer_span(bound: &Bound, spans: &[Option<(i128, i128)>]) -> Option<(i128, i128)> {
    if let Expr::Column(index) = bound.expr
        && let Some(Some(span)) = spans.get(index)
    {
        return Some(*span);
    }
    match &bound.expr {
        Expr::Constant(Value::Int2(value)) => Some((i128::from(*value), i128::from(*value))),
        Expr::Constant(Value::Int4(value)) => Some((i128::from(*value), i128::from(*value))),
        Expr::Constant(Value::Int8(value)) => Some((i128::from(*value), i128::from(*value))),
        Expr::Cast(input)
            if matches!(
                (input.sql_type.pg_type, bound.sql_type.pg_type),
                (PgType::Int2, PgType::Int4 | PgType::Int8) | (PgType::Int4, PgType::Int8)
            ) =>
        {
            integer_span(input, spans)
        }
        _ => integer_range(bound.sql_type.pg_type),
    }
}

/// The least and greatest value each column of `plan`'s rows can take where an integer column's is known narrower than its type's, none for another: a subscript `generate_subscripts` answers over an `int2vector` or `oidvector`, which counts from 0 and so stays below the largest `integer`, and a column computed from one, as a projection, a subquery, a join, a filter, a sort, a group key or `min` and `max` pass it on.
pub(crate) fn column_spans(plan: &Plan) -> Vec<Option<(i128, i128)>> {
    let over = |input: &Plan, bounds: &[Bound]| {
        let spans: Vec<Option<(i128, i128)>> = column_spans(input);
        bounds
            .iter()
            .map(|bound: &Bound| narrowed(bound, &spans))
            .collect::<Vec<_>>()
    };
    let spans: Vec<Option<(i128, i128)>> = match plan {
        Plan::Project(input, targets) => over(input, targets),
        Plan::Filter(input, _)
        | Plan::Gate(input, _)
        | Plan::Sort(input, _)
        | Plan::Limit(input, ..)
        | Plan::Unique(input, _) => column_spans(input),
        Plan::Subquery(query, _) => column_spans(&query.plan),
        Plan::Product(left, right) | Plan::OuterJoin(_, left, right, _) => {
            let mut spans: Vec<Option<(i128, i128)>> = column_spans(left);
            spans.resize(left.width(), None);
            spans.extend(column_spans(right));
            spans
        }
        Plan::SetExpand(expansion) => {
            let mut spans: Vec<Option<(i128, i128)>> = column_spans(&expansion.input);
            spans.resize(expansion.input.width(), None);
            spans.extend(expansion.calls.iter().map(subscript_span));
            spans
        }
        Plan::Aggregate(input, groups, _, aggregates) => {
            let spans: Vec<Option<(i128, i128)>> = column_spans(input);
            groups
                .iter()
                .map(|group: &Bound| narrowed(group, &spans))
                .chain(aggregates.iter().map(|aggregate: &Aggregate| {
                    match (&aggregate.function, aggregate.args.as_slice()) {
                        (AggregateFunction::Min | AggregateFunction::Max, [arg]) => {
                            narrowed(arg, &spans)
                        }
                        _ => None,
                    }
                }))
                .collect()
        }
        Plan::Window(input, _) => column_spans(input),
        _ => Vec::new(),
    };
    spans.into_iter().take(plan.width()).collect()
}

/// `bound`'s span over a row within `spans`, as `integer_span` bounds it, when it is narrower than its type's range.
fn narrowed(bound: &Bound, spans: &[Option<(i128, i128)>]) -> Option<(i128, i128)> {
    integer_span(bound, spans).filter(|span| Some(*span) != integer_range(bound.sql_type.pg_type))
}

/// The span of the subscripts `call` answers when it is `generate_subscripts` over an `int2vector` or `oidvector`, read as its array: from 0 to one less than the largest `integer`, since a vector counts from 0 and holds no more elements than an `integer` counts.
fn subscript_span(call: &Bound) -> Option<(i128, i128)> {
    match &call.expr {
        Expr::Call(Op::GenerateSubscripts, args)
            if args.first().is_some_and(|array: &Bound| {
                matches!(&array.expr, Expr::Cast(input)
                    if matches!(input.sql_type.pg_type, PgType::Int2Vector | PgType::OidVector))
            }) =>
        {
            Some((i128::default(), i128::from(i32::MAX) - 1))
        }
        _ => None,
    }
}

/// The least and greatest value of the integer type `pg_type`; none for another type.
fn integer_range(pg_type: PgType) -> Option<(i128, i128)> {
    match pg_type {
        PgType::Int2 => Some((i128::from(i16::MIN), i128::from(i16::MAX))),
        PgType::Int4 => Some((i128::from(i32::MIN), i128::from(i32::MAX))),
        PgType::Int8 => Some((i128::from(i64::MIN), i128::from(i64::MAX))),
        _ => None,
    }
}

/// Whether `op` over two integers `args`, answering the integer type `result`, cannot overflow: every value the operands can take, as `integer_span` bounds them over a row within `spans`, gives an answer inside `result`'s range, as a `smallint` minus an `integer` constant does, which PostgreSQL's `int24mi` computes as an `integer`.
fn bounded_arithmetic(
    op: Op,
    args: &[Bound],
    result: PgType,
    spans: &[Option<(i128, i128)>],
) -> bool {
    let (Some((low, high)), [left, right]) = (integer_range(result), args) else {
        return false;
    };
    let (Some((a_low, a_high)), Some((b_low, b_high))) =
        (integer_span(left, spans), integer_span(right, spans))
    else {
        return false;
    };
    let (least, greatest): (i128, i128) = match op {
        Op::Add => (a_low + b_low, a_high + b_high),
        Op::Subtract => (a_low - b_high, a_high - b_low),
        Op::Multiply => {
            let corners: [i128; 4] = [
                a_low * b_low,
                a_low * b_high,
                a_high * b_low,
                a_high * b_high,
            ];
            (
                corners.iter().copied().min().unwrap_or(i128::MIN),
                corners.iter().copied().max().unwrap_or(i128::MAX),
            )
        }
        _ => return false,
    };
    low <= least && greatest <= high
}

/// Whether a cast from `from` to `to`, without a type modifier or to a `character varying` or `character` of any length, which an explicit cast cuts to fit, accepts every value of `from`: an integer into a wider integer, `numeric` or a float, `smallint` and `integer` into `oid`, `oid` into `integer` and `bigint`, and a reg type into `oid`, which PostgreSQL reads bit for bit, `real` into `double precision`, an `int2vector` or `oidvector` into its array, and any value into text or `name`.
fn widening(from: PgType, to: PgType) -> bool {
    match (from, to) {
        (_, PgType::Text | PgType::Name | PgType::Varchar | PgType::Bpchar) => {
            from != PgType::Unknown
        }
        (from, PgType::Oid) if reg_kind(from).is_some() => true,
        (PgType::Int2, PgType::Int4 | PgType::Int8)
        | (PgType::Int4, PgType::Int8)
        | (PgType::Int2 | PgType::Int4, PgType::Oid)
        | (PgType::Oid, PgType::Int4 | PgType::Int8)
        | (PgType::Float4, PgType::Float8) => true,
        (PgType::Int2Vector, PgType::Array(element)) => *element == PgType::Int2,
        (PgType::OidVector, PgType::Array(element)) => *element == PgType::Oid,
        (
            PgType::Int2 | PgType::Int4 | PgType::Int8,
            PgType::Numeric | PgType::Float4 | PgType::Float8,
        ) => true,
        _ => false,
    }
}
