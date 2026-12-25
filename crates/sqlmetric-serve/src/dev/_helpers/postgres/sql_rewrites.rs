//! `rewritten`: a client's statement in the forms DataFusion plans where PostgreSQL's differ: function names without their schema, the special registers as calls, no `COLLATE`, `OPERATOR(pg_catalog.~)` as the bare operator, `= ANY` and `<> ALL` of an array as `array_contains`, a `'{...}'` cast to an array as an array, `ARRAY(query)` as an aggregate, the columns of a select beside a wildcard named apart, and `version()` named `version`, a set-returning call a derived table selects unnested, `mod(a, b)` as `a % b`, `(row).field` as `get_field`, `_pg_truetypid` and `_pg_truetypmod` of whole rows as a `CASE`, a cast to an unconstrained `numeric` as `numeric(x)`, which keeps `x`'s places, or of a literal as `NUMERIC_LITERAL`, which takes the places its value needs, an interval's times written as hours, minutes and seconds, and a number with an exponent written out, refused beyond `WRITTEN_OUT_DIGITS` unless it is cast to a float. Adapted from datafusion-pg-catalog 0.19's rewrite rules.

use std::collections::HashSet;
use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::helpers::attached_token::AttachedToken;
use datafusion::sql::sqlparser::ast::{
    AccessExpr, Array, ArrayElemTypeDef, BinaryOperator, CaseWhen, CastKind, CharacterLength,
    DataType, ExactNumberInfo, Expr, Function, FunctionArg, FunctionArgExpr,
    FunctionArgumentClause, FunctionArgumentList, FunctionArguments, GroupByExpr, Ident, Interval,
    ObjectName, ObjectNamePart, OrderBy, OrderByExpr, OrderByKind, Query, Select, SelectItem,
    SelectItemQualifiedWildcardKind, SetExpr, Statement, TableFactor, TableWithJoins,
    UnaryOperator, Value, ValueWithSpan, VisitMut, VisitorMut, visit_expressions,
};
use datafusion::sql::sqlparser::tokenizer::Span;

use crate::dev::_helpers::postgres::numeric_cast::float_text;
use crate::dev::_helpers::postgres::padded_characters::with_padding_refused;
use crate::dev::constants::{
    ARRAY, ARRAY_AGG, ARRAY_CONTAINS, BARE_REGISTERS, BPCHAR_NAME, BPCHAR_OID,
    CHARACTER_TYPE_MARKER, COALESCE, DEFAULT_CHARACTER_LENGTH, DOMAIN_TYPE_TYPE,
    DUPLICATE_ALIAS_PREFIX, FIRST_CHARACTER, FIRST_POSITION, GET_FIELD, MAKE_ARRAY, MOD,
    NO_TYPE_MODIFIER, NUMERIC_CAST, NUMERIC_LITERAL, PARENTHESIS_LESS_REGISTERS, PG_CATALOG,
    REAL_PRECISION, REGEX_OPERATORS, RENAMED_REGISTERS, RPAD, RTRIM, SET_RETURNING_FUNCTIONS,
    SUBSTR, TRUE_TYPE_ID, TRUE_TYPE_MODIFIER, UNNAMED_COLUMN, UNNEST, VARCHAR_NAME, VARCHAR_OID,
    VARHDRSZ, VERSION, WRITTEN_OUT_DIGITS,
};

/// `statement` with each rewrite applied, a `character` value used where its padding would be lost refused first (`padded_characters`).
pub(crate) fn rewritten(statement: Statement) -> Statement {
    let mut statement: Statement = with_padding_refused(statement);
    if let Statement::Query(query) = &mut statement
        && let SetExpr::Select(select) = query.body.as_mut()
    {
        bounded_named(select, true);
    }
    let _ = VisitMut::visit(&mut statement, &mut Expressions);
    if let Statement::Query(query) = &mut statement {
        qualified_by_wildcard(query);
        let ordered: HashSet<String> = ordered_names(query);
        if let SetExpr::Select(select) = query.body.as_mut() {
            aliased_beside_wildcard(select, &ordered);
        }
    }
    statement
}

/// Rewrites each expression and table function DataFusion would not plan as PostgreSQL writes it.
struct Expressions;

impl VisitorMut for Expressions {
    type Break = ();

    fn pre_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        if let SetExpr::Select(select) = query.body.as_mut() {
            bounded_named(select, false);
        }
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, query: &mut Query) -> ControlFlow<Self::Break> {
        if let Some(with) = &mut query.with {
            for table in &mut with.cte_tables {
                rows_selected(&mut table.query);
            }
        }
        *query.body = named_apart_in(&query.body);
        if let SetExpr::Select(select) = query.body.as_mut() {
            for item in &mut select.projection {
                if let Some(named) = version_named(item) {
                    *item = named;
                }
            }
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, table: &mut TableFactor) -> ControlFlow<Self::Break> {
        if let TableFactor::Derived {
            subquery,
            lateral: false,
            ..
        } = table
        {
            rows_selected(subquery);
        }
        if let TableFactor::Table {
            name,
            args: Some(_),
            ..
        } = table
            && let Some(bare) = unqualified(name)
        {
            *name = bare;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expression: &mut Expr) -> ControlFlow<Self::Break> {
        while let Some(replacement) = replaced(expression) {
            *expression = replacement;
        }
        ControlFlow::Continue(())
    }
}

/// `expression` as DataFusion plans it, when it plans it otherwise; each rewrite yields a form it no longer applies to, so applying them until none does ends, as when a `COLLATE` is stripped from a call that is then unqualified.
fn replaced(expression: &Expr) -> Option<Expr> {
    match expression {
        Expr::Cast {
            expr: operand,
            data_type,
            ..
        } if bounded(data_type).is_some() => {
            bounded(data_type).map(|(length, padded)| kept_characters(operand, length, padded))
        }
        Expr::Function(function) => array_of_rows(function)
            .or_else(|| remainder_of(function))
            .or_else(|| true_type_of(function))
            .or_else(|| called_as_datafusion(function).map(Expr::Function)),
        Expr::Identifier(ident) if ident.quote_style.is_none() => BARE_REGISTERS
            .iter()
            .find(|(name, _)| ident.value.eq_ignore_ascii_case(name))
            .map(|(_, call)| called(call, Vec::new())),
        Expr::Collate { expr: inner, .. } => Some(inner.as_ref().clone()),
        Expr::CompoundFieldAccess { root, access_chain } => field_of(root, access_chain),
        Expr::BinaryOp { left, op, right } => {
            builtin_operator(op).map(|op: BinaryOperator| Expr::BinaryOp {
                left: left.clone(),
                op,
                right: right.clone(),
            })
        }
        Expr::AnyOp {
            left,
            compare_op: BinaryOperator::Eq,
            right,
            ..
        } => Some(contains(left, right)),
        Expr::AllOp {
            left,
            compare_op: BinaryOperator::NotEq,
            right,
        } => Some(Expr::UnaryOp {
            op: UnaryOperator::Not,
            expr: Box::new(contains(left, right)),
        }),
        Expr::Cast {
            kind: CastKind::DoubleColon,
            expr: operand,
            data_type: DataType::Array(element),
            ..
        } => array_literal(operand).map(|items| {
            Expr::Array(Array {
                elem: literals(items, text_element(element)),
                named: true,
            })
        }),
        Expr::Cast {
            kind: CastKind::Cast | CastKind::DoubleColon,
            expr: operand,
            data_type:
                DataType::Numeric(ExactNumberInfo::None) | DataType::Decimal(ExactNumberInfo::None),
            ..
        } => Some(match (float_literal_text(operand), operand.as_ref()) {
            (Some(text), _) => called(
                NUMERIC_LITERAL,
                vec![Expr::value(Value::SingleQuotedString(text))],
            ),
            (
                None,
                literal @ Expr::Value(ValueWithSpan {
                    value: Value::SingleQuotedString(_) | Value::Number(..) | Value::Null,
                    ..
                }),
            ) => called(NUMERIC_LITERAL, vec![literal.clone()]),
            (None, operand) => called(NUMERIC_CAST, vec![operand.clone()]),
        }),
        Expr::Cast {
            kind,
            expr: operand,
            data_type,
            array,
            format,
        } if single_float(data_type).is_some() => match operand.as_ref() {
            Expr::Value(ValueWithSpan {
                value: Value::Number(number, _),
                ..
            }) if number.contains(['e', 'E']) => Some(Expr::Cast {
                kind: kind.clone(),
                expr: Box::new(Expr::value(Value::SingleQuotedString(number.clone()))),
                data_type: data_type.clone(),
                array: *array,
                format: format.clone(),
            }),
            _ => None,
        },
        Expr::Value(ValueWithSpan {
            value: Value::Number(number, long),
            span,
        }) => written_out(number, *long, *span),
        Expr::Interval(interval) if interval.leading_field.is_none() => {
            let words: String = interval_words(quoted_text(&interval.value)?)?;
            Some(Expr::Interval(Interval {
                value: Box::new(Expr::value(Value::SingleQuotedString(words))),
                ..interval.clone()
            }))
        }
        Expr::Cast {
            kind,
            expr: operand,
            data_type: data_type @ DataType::Interval { .. },
            array,
            format,
        } => {
            let words: String = interval_words(quoted_text(operand)?)?;
            Some(Expr::Cast {
                kind: kind.clone(),
                expr: Box::new(Expr::value(Value::SingleQuotedString(words))),
                data_type: data_type.clone(),
                array: *array,
                format: format.clone(),
            })
        }
        _ => None,
    }
}

/// `number`, written with an exponent, as `1.5e3` or `2E-2`, written out with its places, as PostgreSQL reads it as a `numeric`, `1500` or `0.02`; as a call to `NUMERIC_LITERAL` of its text when that takes more than `WRITTEN_OUT_DIGITS` digits, as `1e400` does, which refuses it; none when it has no exponent. A number with an exponent cast to a float, as `1.5e300::float8`, is cast from its text instead.
fn written_out(number: &str, long: bool, span: Span) -> Option<Expr> {
    let (mantissa, exponent) = number.split_once(['e', 'E'])?;
    let (whole, fraction): (&str, &str) = mantissa.split_once('.').unwrap_or((mantissa, ""));
    let exponent: i64 = match exponent.parse::<i64>() {
        Ok(exponent) => exponent,
        Err(_) => return None,
    };
    let digits: String = format!("{whole}{fraction}");
    if !digits.bytes().all(|byte: u8| byte.is_ascii_digit()) {
        return None;
    }
    let point: i64 = whole.len() as i64 + exponent;
    let length: i64 = digits.len() as i64;
    let width: i64 = point.max(length) - point.min(0);
    if width > WRITTEN_OUT_DIGITS as i64 {
        return Some(called(
            NUMERIC_LITERAL,
            vec![Expr::value(Value::SingleQuotedString(number.to_string()))],
        ));
    }
    let text: String = match (point <= 0, point >= length) {
        (true, _) => format!("0.{}{digits}", "0".repeat((-point) as usize)),
        (false, true) => format!("{digits}{}", "0".repeat((point - length) as usize)),
        (false, false) => {
            let (left, right) = digits.split_at(point as usize);
            format!("{left}.{right}")
        }
    };
    let trimmed: &str = text.trim_start_matches('0');
    let plain: String = match trimmed.starts_with('.') || trimmed.is_empty() {
        true => format!("0{trimmed}"),
        false => trimmed.to_string(),
    };
    Some(Expr::Value(ValueWithSpan {
        value: Value::Number(plain, long),
        span,
    }))
}

/// The text of the `numeric` PostgreSQL casts `expression` to when it is a number or string literal cast to a float, as `1e-12::float8` is `0.000000000001`, so the cast's places come from its value; none otherwise.
fn float_literal_text(expression: &Expr) -> Option<String> {
    let Expr::Cast {
        expr: operand,
        data_type,
        ..
    } = expression
    else {
        return None;
    };
    let single: bool = single_float(data_type)?;
    let text: &str = match operand.as_ref() {
        Expr::Value(ValueWithSpan {
            value: Value::Number(number, _),
            ..
        }) => number.as_str(),
        literal => quoted_text(literal)?,
    };
    float_text(text, single)
}

/// Whether `data_type`, a float type, is a `real` rather than a `double precision`; none for another type.
fn single_float(data_type: &DataType) -> Option<bool> {
    match data_type {
        DataType::DoublePrecision | DataType::Double(_) | DataType::Float8 | DataType::Float64 => {
            Some(false)
        }
        DataType::Float4 | DataType::Float32 | DataType::Real => Some(true),
        DataType::Float(ExactNumberInfo::Precision(precision)) => {
            Some(*precision <= REAL_PRECISION)
        }
        DataType::Float(_) => Some(false),
        _ => None,
    }
}

/// `function`, a call of PostgreSQL's `mod(a, b)`, as `(a) % (b)`, which DataFusion has no function for; none for another call.
fn remainder_of(function: &Function) -> Option<Expr> {
    let [ObjectNamePart::Identifier(name)] = function.name.0.as_slice() else {
        return None;
    };
    let FunctionArguments::List(list) = &function.args else {
        return None;
    };
    let [
        FunctionArg::Unnamed(FunctionArgExpr::Expr(dividend)),
        FunctionArg::Unnamed(FunctionArgExpr::Expr(divisor)),
    ] = list.args.as_slice()
    else {
        return None;
    };
    name.value
        .eq_ignore_ascii_case(MOD)
        .then(|| Expr::BinaryOp {
            left: Box::new(Expr::Nested(Box::new(dividend.clone()))),
            op: BinaryOperator::Modulo,
            right: Box::new(Expr::Nested(Box::new(divisor.clone()))),
        })
}

/// `(row).field`, a field of a parenthesised composite such as `(_pg_expandarray(a)).n`, as `get_field(row, 'field')`, the field's name folded to lower case unless quoted, as PostgreSQL folds it, which DataFusion plans where it does not plan the field access, with any further access kept; none for another access, such as a qualified column.
fn field_of(root: &Expr, access_chain: &[AccessExpr]) -> Option<Expr> {
    let Expr::Nested(row) = root else {
        return None;
    };
    let [AccessExpr::Dot(Expr::Identifier(field)), rest @ ..] = access_chain else {
        return None;
    };
    let read: Expr = called(
        GET_FIELD,
        vec![
            row.as_ref().clone(),
            Expr::value(Value::SingleQuotedString(match field.quote_style {
                Some(_) => field.value.clone(),
                None => field.value.to_ascii_lowercase(),
            })),
        ],
    );
    Some(match rest.is_empty() {
        true => read,
        false => Expr::CompoundFieldAccess {
            root: Box::new(Expr::Nested(Box::new(read))),
            access_chain: rest.to_vec(),
        },
    })
}

/// `function`, a call of `_pg_truetypid(a.*, t.*)` or `_pg_truetypmod(a.*, t.*)` on a `pg_attribute` row and its `pg_type` row, as the `CASE` PostgreSQL 17 defines it with: a domain's base type and modifier, `t.typbasetype` and `t.typtypmod`, and otherwise the column's, `a.atttypid` and `a.atttypmod`; NULL for a row an outer join leaves empty, as the strict function answers. DataFusion takes no whole row as an argument. None for another call.
fn true_type_of(function: &Function) -> Option<Expr> {
    let [ObjectNamePart::Identifier(name)] = function.name.0.as_slice() else {
        return None;
    };
    let (domain_column, column) = match name.value.to_ascii_lowercase().as_str() {
        TRUE_TYPE_ID => ("typbasetype", "atttypid"),
        TRUE_TYPE_MODIFIER => ("typtypmod", "atttypmod"),
        _ => return None,
    };
    let FunctionArguments::List(list) = &function.args else {
        return None;
    };
    let [
        FunctionArg::Unnamed(FunctionArgExpr::QualifiedWildcard(attribute)),
        FunctionArg::Unnamed(FunctionArgExpr::QualifiedWildcard(type_row)),
    ] = list.args.as_slice()
    else {
        return None;
    };
    let read = |row: &ObjectName, column: &str| {
        Expr::CompoundIdentifier(
            row.0
                .iter()
                .filter_map(ObjectNamePart::as_ident)
                .cloned()
                .chain(std::iter::once(Ident::new(column)))
                .collect(),
        )
    };
    Some(Expr::Case {
        case_token: AttachedToken::empty(),
        end_token: AttachedToken::empty(),
        operand: None,
        conditions: vec![
            CaseWhen {
                condition: Expr::BinaryOp {
                    left: Box::new(Expr::IsNull(Box::new(read(type_row, "oid")))),
                    op: BinaryOperator::Or,
                    right: Box::new(Expr::IsNull(Box::new(read(attribute, "attrelid")))),
                },
                result: Expr::value(Value::Null),
            },
            CaseWhen {
                condition: Expr::BinaryOp {
                    left: Box::new(read(type_row, "typtype")),
                    op: BinaryOperator::Eq,
                    right: Box::new(Expr::value(Value::SingleQuotedString(
                        DOMAIN_TYPE_TYPE.to_owned(),
                    ))),
                },
                result: read(type_row, domain_column),
            },
        ],
        else_result: Some(Box::new(read(attribute, column))),
    })
}

/// The text `expression` writes, when it is a quoted string.
fn quoted_text(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Value(ValueWithSpan {
            value: Value::SingleQuotedString(text),
            ..
        }) => Some(text.as_str()),
        _ => None,
    }
}

/// `text`, an interval as PostgreSQL reads it, with each time written as `hours:minutes[:seconds]`, such as `1 day -02:30:00.5`, written as the hours, minutes and seconds DataFusion reads, `1 day -2 hours -30 minutes -0.5 seconds`, each taking the time's sign; none when it writes no such time.
fn interval_words(text: &str) -> Option<String> {
    let mut changed: bool = false;
    let words: Vec<String> = text
        .split_whitespace()
        .map(|word: &str| match time_words(word) {
            Some(time) => {
                changed = true;
                time
            }
            None => word.to_string(),
        })
        .collect();
    changed.then(|| words.join(" "))
}

/// `word`, a time such as `-02:30:00.5`, as its hours, minutes and seconds, each with its sign; none when it is no time.
fn time_words(word: &str) -> Option<String> {
    let (sign, time): (&str, &str) = match word.strip_prefix('-') {
        Some(time) => ("-", time),
        None => ("", word.strip_prefix('+').unwrap_or(word)),
    };
    let parts: Vec<&str> = time.split(':').collect();
    let (hours, minutes, seconds): (&str, &str, &str) = match parts.as_slice() {
        [hours, minutes] => (hours, minutes, "0"),
        [hours, minutes, seconds] => (hours, minutes, seconds),
        _ => return None,
    };
    let digits =
        |part: &str| !part.is_empty() && part.bytes().all(|byte: u8| byte.is_ascii_digit());
    let fraction: bool = match seconds.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(seconds),
    };
    (digits(hours) && digits(minutes) && fraction)
        .then(|| format!("{sign}{hours} hours {sign}{minutes} minutes {sign}{seconds} seconds"))
}

/// Each select of `body`, through its set operations, with its columns named apart.
fn named_apart_in(body: &SetExpr) -> SetExpr {
    match body {
        SetExpr::Select(select) => SetExpr::Select(Box::new(Select {
            projection: named_apart(&select.projection),
            ..select.as_ref().clone()
        })),
        SetExpr::SetOperation {
            op,
            set_quantifier,
            left,
            right,
        } => SetExpr::SetOperation {
            op: *op,
            set_quantifier: *set_quantifier,
            left: Box::new(named_apart_in(left)),
            right: Box::new(named_apart_in(right)),
        },
        other => other.clone(),
    }
}

/// `projection` with each unnamed column whose text repeats the name of a column before it named that text and its position, counting from 1, as `NULL_3`: PostgreSQL allows two columns of one name, as psql's `\d` selects `NULL, NULL`, and DataFusion refuses them.
fn named_apart(projection: &[SelectItem]) -> Vec<SelectItem> {
    let mut names: HashSet<String> = HashSet::new();
    projection
        .iter()
        .enumerate()
        .map(|(position, item): (usize, &SelectItem)| match item {
            SelectItem::UnnamedExpr(expression) if !names.insert(expression.to_string()) => {
                SelectItem::ExprWithAlias {
                    expr: expression.clone(),
                    alias: Ident::with_quote('"', format!("{expression}_{}", position + 1)),
                }
            }
            SelectItem::ExprWithAlias { alias, .. } => {
                names.insert(alias.value.clone());
                item.clone()
            }
            _ => item.clone(),
        })
        .collect()
}

/// `query`, a derived table's that is not `LATERAL` or a common table expression's, with each of `SET_RETURNING_FUNCTIONS` it selects as a column, as SQLAlchemy selects `generate_subscripts(indkey, 1) AS ord`, unnested, under the name it had: the query reading it then plans the column as the type of its rows, as `ord + 1` needs, where DataFusion plans it as a list before `SetReturningRows` runs. An unaliased call keeps the function's name, as PostgreSQL names its column.
fn rows_selected(query: &mut Query) {
    let SetExpr::Select(select) = query.body.as_mut() else {
        return;
    };
    for item in &mut select.projection {
        let (call, alias): (&Expr, Option<&Ident>) = match &*item {
            SelectItem::UnnamedExpr(call) => (call, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias)),
            _ => continue,
        };
        let Expr::Function(function) = call else {
            continue;
        };
        let Some(name) = function
            .name
            .0
            .last()
            .and_then(ObjectNamePart::as_ident)
            .map(|name: &Ident| name.value.to_ascii_lowercase())
            .filter(|name: &String| SET_RETURNING_FUNCTIONS.contains(&name.as_str()))
        else {
            continue;
        };
        *item = SelectItem::ExprWithAlias {
            expr: Expr::Function(called_function(UNNEST, vec![call.clone()])),
            alias: alias.cloned().unwrap_or_else(|| Ident::new(name)),
        };
    }
}

/// `item` named `version` when it is an unaliased `version()`, as PostgreSQL names it, where DataFusion names it `version()`.
fn version_named(item: &SelectItem) -> Option<SelectItem> {
    let SelectItem::UnnamedExpr(Expr::Function(function)) = item else {
        return None;
    };
    let FunctionArguments::List(arguments) = &function.args else {
        return None;
    };
    (arguments.args.is_empty() && function.name.to_string().eq_ignore_ascii_case(VERSION)).then(
        || SelectItem::ExprWithAlias {
            expr: Expr::Function(function.clone()),
            alias: Ident::new(VERSION),
        },
    )
}

/// `function`, when it is `ARRAY(query)` of a plain select of one column, as the aggregate PostgreSQL answers it with: `COALESCE((SELECT array_agg(column ORDER BY ...) FROM ...), ARRAY[])`, the query's order, by expression or by position 1, taken into the aggregate, and no rows answering an empty array, as PostgreSQL's does, where `array_agg` answers NULL. DataFusion plans no subquery as a function's argument; a query with a limit, `DISTINCT`, grouping or a set operation is left for the statement guard to refuse.
fn array_of_rows(function: &Function) -> Option<Expr> {
    let FunctionArguments::Subquery(query) = &function.args else {
        return None;
    };
    if !function.name.to_string().eq_ignore_ascii_case(ARRAY)
        || query.limit_clause.is_some()
        || query.fetch.is_some()
        || query.with.is_some()
    {
        return None;
    }
    let SetExpr::Select(select) = query.body.as_ref() else {
        return None;
    };
    let ungrouped: bool = matches!(&select.group_by, GroupByExpr::Expressions(expressions, _) if expressions.is_empty());
    if select.distinct.is_some() || select.having.is_some() || !ungrouped {
        return None;
    }
    let [SelectItem::UnnamedExpr(element) | SelectItem::ExprWithAlias { expr: element, .. }] =
        select.projection.as_slice()
    else {
        return None;
    };
    let orders: Vec<OrderByExpr> = match &query.order_by {
        None => Vec::new(),
        Some(OrderBy {
            kind: OrderByKind::Expressions(orders),
            ..
        }) => orders
            .iter()
            .map(|order: &OrderByExpr| ordered_by(order, element))
            .collect::<Option<Vec<OrderByExpr>>>()?,
        Some(_) => return None,
    };
    let aggregate: Expr = Expr::Function(Function {
        args: FunctionArguments::List(FunctionArgumentList {
            clauses: if orders.is_empty() {
                Vec::new()
            } else {
                vec![FunctionArgumentClause::OrderBy(orders)]
            },
            ..argument_list(vec![element.clone()])
        }),
        ..called_function(ARRAY_AGG, Vec::new())
    });
    let aggregated: Query = Query {
        body: Box::new(SetExpr::Select(Box::new(Select {
            projection: vec![SelectItem::UnnamedExpr(aggregate)],
            ..select.as_ref().clone()
        }))),
        order_by: None,
        ..query.as_ref().clone()
    };
    Some(called(
        COALESCE,
        vec![
            Expr::Subquery(Box::new(aggregated)),
            called(MAKE_ARRAY, Vec::new()),
        ],
    ))
}

/// `order` with the select's one column, `element`, for a position, which may only be 1; none for another position.
fn ordered_by(order: &OrderByExpr, element: &Expr) -> Option<OrderByExpr> {
    let Expr::Value(ValueWithSpan {
        value: Value::Number(position, _),
        ..
    }) = &order.expr
    else {
        return Some(order.clone());
    };
    (position == FIRST_POSITION).then(|| OrderByExpr {
        expr: element.clone(),
        ..order.clone()
    })
}

/// `name` without its schema, when it has one: DataFusion knows functions by their bare names.
fn unqualified(name: &ObjectName) -> Option<ObjectName> {
    match name.0.as_slice() {
        [_, .., last] => Some(ObjectName(vec![last.clone()])),
        _ => None,
    }
}

/// `function` as DataFusion calls it, when it calls it otherwise: by its bare name, and under DataFusion's name for it when it is one of `RENAMED_REGISTERS`, called with parentheses unless its new name is one of `PARENTHESIS_LESS_REGISTERS`, which sqlparser reads only without.
fn called_as_datafusion(function: &Function) -> Option<Function> {
    let bare: Option<ObjectName> = unqualified(&function.name);
    let name: &ObjectName = bare.as_ref().unwrap_or(&function.name);
    let renamed: Option<&str> = name
        .0
        .last()
        .and_then(|part| part.as_ident())
        .and_then(|ident: &Ident| {
            RENAMED_REGISTERS
                .iter()
                .find(|(register, _)| ident.value.eq_ignore_ascii_case(register))
        })
        .map(|(_, renamed)| *renamed);
    let Some(renamed) = renamed else {
        return bare.map(|name: ObjectName| Function {
            name,
            ..function.clone()
        });
    };
    let args: FunctionArguments = match &function.args {
        FunctionArguments::None if !PARENTHESIS_LESS_REGISTERS.contains(&renamed) => {
            FunctionArguments::List(argument_list(Vec::new()))
        }
        args => args.clone(),
    };
    Some(Function {
        name: ObjectName::from(vec![Ident::new(renamed)]),
        args,
        ..function.clone()
    })
}

/// The builtin operator DataFusion knows `op` as, when it is a regex operator called as `OPERATOR(pg_catalog.~)`.
fn builtin_operator(op: &BinaryOperator) -> Option<BinaryOperator> {
    let BinaryOperator::PGCustomBinaryOperator(parts) = op else {
        return None;
    };
    let [schema, name] = parts.as_slice() else {
        return None;
    };
    if schema != PG_CATALOG {
        return None;
    }
    REGEX_OPERATORS
        .iter()
        .find(|(symbol, _)| symbol == name)
        .map(|(_, builtin)| builtin.clone())
}

/// `array_contains(right, left)`, `right` read as an array of text when it is a `'{...}'` literal.
fn contains(left: &Expr, right: &Expr) -> Expr {
    let array: Expr = match array_literal(right) {
        Some(items) => Expr::Array(Array {
            elem: literals(items, true),
            named: true,
        }),
        None => right.clone(),
    };
    called(ARRAY_CONTAINS, vec![array, left.clone()])
}

/// The items of `expression` when it is an array literal, `'{a, b}'`.
fn array_literal(expression: &Expr) -> Option<Vec<String>> {
    let Expr::Value(value) = expression else {
        return None;
    };
    let Value::SingleQuotedString(literal) = &value.value else {
        return None;
    };
    let inner: &str = literal.trim().strip_prefix('{')?.strip_suffix('}')?;
    Some(
        inner
            .split(',')
            .map(str::trim)
            .filter(|item| !item.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// Whether an array of `element` holds text.
fn text_element(element: &ArrayElemTypeDef) -> bool {
    let data_type: &DataType = match element {
        ArrayElemTypeDef::AngleBracket(data_type)
        | ArrayElemTypeDef::SquareBracket(data_type, _)
        | ArrayElemTypeDef::Parenthesis(data_type) => data_type,
        ArrayElemTypeDef::None => return false,
    };
    matches!(
        data_type,
        DataType::Text | DataType::Varchar(_) | DataType::Char(_) | DataType::String(_)
    )
}

/// `items` as text literals when `text`, else as numbers.
fn literals(items: Vec<String>, text: bool) -> Vec<Expr> {
    items
        .into_iter()
        .map(|item: String| literal_of(item, text))
        .collect()
}

/// `item` as a text literal when `text`, else as a number.
fn literal_of(item: String, text: bool) -> Expr {
    let value: Value = if text {
        Value::SingleQuotedString(item)
    } else {
        Value::Number(item, false)
    };
    Expr::Value(value.into())
}

/// The length a cast to `data_type` keeps, none for every character, and whether it is a `character`, which PostgreSQL pads: `varchar(n)`, `character varying(n)`, `char(n)`, `character(n)` and `bpchar(n)`, `char` and `character` alone being `char(1)`, and `bpchar` alone, which keeps every character and pads none; none for any other type, such as `varchar` alone.
pub(crate) fn bounded(data_type: &DataType) -> Option<(Option<u64>, bool)> {
    let length = |size: &Option<CharacterLength>, unsized_length: Option<u64>| match size {
        Some(CharacterLength::IntegerLength { length, .. }) => Some(*length),
        Some(CharacterLength::Max) => None,
        None => unsized_length,
    };
    let declared = |length: Option<u64>, padded: bool| {
        length
            .filter(|length: &u64| *length > 0)
            .map(|length: u64| (Some(length), padded))
    };
    match data_type {
        DataType::Varchar(size)
        | DataType::CharacterVarying(size)
        | DataType::CharVarying(size) => declared(length(size, None), false),
        DataType::Char(size) | DataType::Character(size) => {
            declared(length(size, Some(DEFAULT_CHARACTER_LENGTH)), true)
        }
        DataType::Custom(name, modifiers) if bpchar(name) => match modifiers.as_slice() {
            [] => Some((None, true)),
            [modifier] => match modifier.parse::<u64>() {
                Ok(length) => declared(Some(length), true),
                Err(_) => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Whether `name` is PostgreSQL's `bpchar`, with or without its schema.
pub(crate) fn bpchar(name: &ObjectName) -> bool {
    matches!(
        name.0.last(),
        Some(ObjectNamePart::Identifier(identifier))
            if identifier.quote_style.is_none() && identifier.value.eq_ignore_ascii_case(BPCHAR_NAME)
    )
}

/// `operand` cast to a bounded character type as PostgreSQL casts it explicitly: read as text, its first `length` characters when the type has a length, and a `character`'s without their trailing spaces, as PostgreSQL compares a `character` and reads it as text.
fn kept_characters(operand: &Expr, length: Option<u64>, padded: bool) -> Expr {
    let text: Expr = Expr::Cast {
        kind: CastKind::Cast,
        expr: Box::new(operand.clone()),
        data_type: DataType::Varchar(None),
        array: false,
        format: None,
    };
    let kept: Expr = match length {
        Some(length) => called(
            SUBSTR,
            vec![
                text,
                literal_of(FIRST_CHARACTER.to_owned(), false),
                literal_of(length.to_string(), false),
            ],
        ),
        None => text,
    };
    match padded {
        true => called(RTRIM, vec![kept]),
        false => kept,
    }
}

/// `select` with each column holding a cast to a bounded character type named, when unnamed, as PostgreSQL names it, so its rewrite keeps that name, and, when `outermost`, a column that is such a cast written and described as `described_characters` writes it. A name a column before it holds is kept apart as `named_apart` keeps it.
fn bounded_named(select: &mut Select, outermost: bool) {
    let mut names: HashSet<String> = HashSet::new();
    for (position, item) in select.projection.iter_mut().enumerate() {
        let (expression, alias): (&Expr, Option<Ident>) = match item {
            SelectItem::UnnamedExpr(expression) => (expression, None),
            SelectItem::ExprWithAlias { expr, alias } => (expr, Some(alias.clone())),
            _ => continue,
        };
        if !holds_bounded_cast(expression) {
            if let Some(alias) = alias {
                names.insert(alias.value);
            }
            continue;
        }

        let alias: Ident = alias.unwrap_or_else(|| {
            let name: String = column_named(expression)
                .0
                .unwrap_or_else(|| UNNAMED_COLUMN.to_owned());
            match names.contains(&name) {
                true => Ident::with_quote('"', format!("{name}_{}", position + 1)),
                false => Ident::with_quote('"', name),
            }
        });
        names.insert(alias.value.clone());
        let value: Expr = match outermost {
            true => described_characters(expression).unwrap_or_else(|| expression.clone()),
            false => expression.clone(),
        };
        *item = SelectItem::ExprWithAlias { expr: value, alias };
    }
}

/// `expression`, an outermost column, as PostgreSQL writes and describes it when it is a cast to a bounded character type: a `character(n)` padded to `n` with spaces, a `bpchar` with the trailing spaces it was given, each cast to `CHARACTER_TYPE_MARKER` with its type's oid and modifier, so the column is described as that type. None for any other column.
fn described_characters(expression: &Expr) -> Option<Expr> {
    let Expr::Cast {
        expr: operand,
        data_type,
        ..
    } = expression
    else {
        return None;
    };
    let typmod = |length: u64| (length.cast_signed() + VARHDRSZ).to_string();
    let (oid, typmod, value): (i64, String, Expr) = match bounded(data_type)? {
        (Some(length), true) => (
            BPCHAR_OID,
            typmod(length),
            called(
                RPAD,
                vec![expression.clone(), literal_of(length.to_string(), false)],
            ),
        ),
        (None, _) => (
            BPCHAR_OID,
            NO_TYPE_MODIFIER.to_string(),
            Expr::Cast {
                kind: CastKind::Cast,
                expr: operand.clone(),
                data_type: DataType::Varchar(None),
                array: false,
                format: None,
            },
        ),
        (Some(length), false) => (VARCHAR_OID, typmod(length), expression.clone()),
    };
    Some(Expr::Cast {
        kind: CastKind::Cast,
        expr: Box::new(value),
        data_type: DataType::Custom(
            ObjectName::from(vec![Ident::new(CHARACTER_TYPE_MARKER)]),
            vec![oid.to_string(), typmod],
        ),
        array: false,
        format: None,
    })
}

/// Whether `expression` casts anything to a bounded character type, which `replaced` rewrites as a call DataFusion would name the column by.
fn holds_bounded_cast(expression: &Expr) -> bool {
    visit_expressions(expression, |each: &Expr| match each {
        Expr::Cast { data_type, .. } if bounded(data_type).is_some() => ControlFlow::Break(()),
        _ => ControlFlow::Continue(()),
    })
    .is_break()
}

/// The name PostgreSQL 17's `FigureColname` gives a column of `expression`, and how strongly, as the engine's `column_names` reads it: a column's or a call's name (2), else a bounded character cast's type name (1), else none (0).
fn column_named(expression: &Expr) -> (Option<String>, u8) {
    match expression {
        Expr::Nested(inner) => column_named(inner),
        Expr::Identifier(identifier) => (Some(folded(identifier)), 2),
        Expr::CompoundIdentifier(parts) => (parts.last().map(folded), 2),
        Expr::Function(function) => match function.name.0.last() {
            Some(ObjectNamePart::Identifier(identifier)) => (Some(folded(identifier)), 2),
            _ => (None, 0),
        },
        Expr::Cast {
            expr: operand,
            data_type,
            ..
        } => match column_named(operand) {
            (name, strength) if strength > 1 => (name, strength),
            _ => match bounded(data_type) {
                Some((_, true)) => (Some(BPCHAR_NAME.to_owned()), 1),
                Some((_, false)) => (Some(VARCHAR_NAME.to_owned()), 1),
                None => (None, 0),
            },
        },
        _ => (None, 0),
    }
}

/// A call of `name` with `arguments`.
fn called(name: &str, arguments: Vec<Expr>) -> Expr {
    Expr::Function(called_function(name, arguments))
}

/// The function call of `name` with `arguments`.
fn called_function(name: &str, arguments: Vec<Expr>) -> Function {
    Function {
        name: ObjectName::from(vec![Ident::new(name)]),
        args: FunctionArguments::List(argument_list(arguments)),
        uses_odbc_syntax: false,
        parameters: FunctionArguments::None,
        filter: None,
        null_treatment: None,
        over: None,
        within_group: Vec::new(),
    }
}

/// `arguments` as a function's argument list.
fn argument_list(arguments: Vec<Expr>) -> FunctionArgumentList {
    FunctionArgumentList {
        args: arguments
            .into_iter()
            .map(|argument| FunctionArg::Unnamed(FunctionArgExpr::Expr(argument)))
            .collect(),
        duplicate_treatment: None,
        clauses: Vec::new(),
    }
}

/// The name of a qualified wildcard, as `n` in `n.*`.
fn wildcard_name(item: &SelectItem) -> Option<String> {
    let SelectItem::QualifiedWildcard(SelectItemQualifiedWildcardKind::ObjectName(name), _) = item
    else {
        return None;
    };
    Some(name.to_string())
}

/// The bare names `query` orders by, lowercased, as `ORDER BY table_name` reads a selected column by its name.
fn ordered_names(query: &Query) -> HashSet<String> {
    match query.order_by.as_ref().map(|order| &order.kind) {
        Some(OrderByKind::Expressions(orders)) => orders
            .iter()
            .filter_map(|order: &OrderByExpr| match &order.expr {
                Expr::Identifier(name) => Some(name.value.to_lowercase()),
                _ => None,
            })
            .collect(),
        _ => HashSet::new(),
    }
}

/// `select` with each column it may also select through a wildcard aliased apart with `DUPLICATE_ALIAS_PREFIX`, which the row description drops again: a column it names, as `n.oid` beside `n.*`, and a column it aliases, as `COALESCE(T.table_name, ...) AS TABLE_NAME` beside `T.*`, unless the query orders by that alias in `ordered`. PostgreSQL answers two columns of one name; DataFusion refuses them.
fn aliased_beside_wildcard(select: &mut Select, ordered: &HashSet<String>) {
    let wildcards: HashSet<String> = select.projection.iter().filter_map(wildcard_name).collect();
    let bare: bool = select
        .projection
        .iter()
        .any(|item| matches!(item, SelectItem::Wildcard(_)));
    if wildcards.is_empty() && !bare {
        return;
    }
    for item in &mut select.projection {
        if let SelectItem::ExprWithAlias { alias, .. } = item {
            if !ordered.contains(&alias.value.to_lowercase()) {
                *alias =
                    Ident::with_quote('"', format!("{DUPLICATE_ALIAS_PREFIX}{}", folded(alias)));
            }
            continue;
        }
        let SelectItem::UnnamedExpr(expression) = item else {
            continue;
        };
        let column: Option<Ident> = match expression {
            Expr::Identifier(ident) => Some(ident.clone()),
            Expr::CompoundIdentifier(parts) => match parts.split_last() {
                Some((last, table)) if !table.is_empty() => {
                    let table: String = ObjectName::from(table.to_vec()).to_string();
                    wildcards.contains(&table).then(|| last.clone())
                }
                _ => None,
            },
            _ => None,
        };
        if let Some(column) = column {
            *item = SelectItem::ExprWithAlias {
                expr: expression.clone(),
                alias: Ident::new(format!("{DUPLICATE_ALIAS_PREFIX}{}", column.value)),
            };
        }
    }
}

/// `name` as PostgreSQL names a column with it: as written when quoted, lowercased otherwise.
fn folded(name: &Ident) -> String {
    match name.quote_style {
        Some(_) => name.value.clone(),
        None => name.value.to_lowercase(),
    }
}

/// `query`'s unqualified columns in its filter and order qualified by its one qualified wildcard's table, when it selects one and reads aliased tables, unless the name is a table alias or a column it selects, as DataFusion cannot tell which table such a column is in.
fn qualified_by_wildcard(query: &mut Query) {
    let SetExpr::Select(select) = query.body.as_mut() else {
        return;
    };
    let aliases: HashSet<String> = select.from.iter().flat_map(table_aliases).collect();
    let wildcards: Vec<String> = select.projection.iter().filter_map(wildcard_name).collect();
    let [wildcard] = wildcards.as_slice() else {
        return;
    };
    if aliases.is_empty() {
        return;
    }
    let selected: HashSet<String> = select
        .projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. } => Some(alias.value.clone()),
            SelectItem::UnnamedExpr(Expr::Identifier(ident)) => Some(ident.value.clone()),
            _ => None,
        })
        .collect();
    let names = Names {
        wildcard,
        aliases: &aliases,
        selected: &selected,
    };
    if let Some(selection) = &mut select.selection {
        *selection = names.qualified(selection);
    }
    if let Some(OrderByKind::Expressions(orders)) =
        query.order_by.as_mut().map(|order| &mut order.kind)
    {
        for order in orders {
            order.expr = names.qualified(&order.expr);
        }
    }
}

/// The names a select's unqualified columns are read against: its wildcard's table, its tables' aliases and the columns it selects.
struct Names<'a> {
    wildcard: &'a str,
    aliases: &'a HashSet<String>,
    selected: &'a HashSet<String>,
}

impl Names<'_> {
    /// `expression` with its unqualified columns, through comparisons and logic, qualified by the wildcard's table.
    fn qualified(&self, expression: &Expr) -> Expr {
        match expression {
            Expr::Identifier(ident)
                if !self.aliases.contains(&ident.value)
                    && !self.selected.contains(&ident.value) =>
            {
                Expr::CompoundIdentifier(vec![Ident::new(self.wildcard), ident.clone()])
            }
            Expr::BinaryOp { left, op, right } => Expr::BinaryOp {
                left: Box::new(self.qualified(left)),
                op: op.clone(),
                right: Box::new(self.qualified(right)),
            },
            other => other.clone(),
        }
    }
}

/// The aliases of the tables `from` reads: its first and each it joins.
fn table_aliases(from: &TableWithJoins) -> Vec<String> {
    std::iter::once(&from.relation)
        .chain(from.joins.iter().map(|join| &join.relation))
        .filter_map(|relation| match relation {
            TableFactor::Table {
                alias: Some(alias), ..
            } => Some(alias.name.value.clone()),
            _ => None,
        })
        .collect()
}
