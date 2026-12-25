//! `with_padding_refused`: where the fallback answers a `character` value. `sql_rewrites` reads every cast to `character` as text without its trailing spaces, as PostgreSQL 17 reads one into a text function, `||`, a comparison or a further cast, and pads it again only as a whole outermost column; anywhere else, such as `LIKE`, `concat`, `octet_length`, `coalesce`, an aggregate or a subquery's column, PostgreSQL keeps its padding, so the statement is refused rather than answered without it.

use std::collections::HashSet;
use std::ops::ControlFlow;

use datafusion::sql::sqlparser::ast::{
    BinaryOperator, CastKind, CharacterLength, DataType, Expr, Function, FunctionArg,
    FunctionArgExpr, FunctionArguments, Ident, ObjectName, ObjectNamePart, SelectItem, SetExpr,
    Statement, Value, ValueWithSpan, visit_expressions, visit_expressions_mut,
};

use crate::dev::_helpers::postgres::sql_rewrites::{bounded, bpchar};
use crate::dev::constants::{
    CHARACTER_REFUSAL_MARKER, FEATURE_NOT_SUPPORTED, INVALID_PARAMETER_VALUE, MAX_CHARACTER_LENGTH,
    NAME_TYPE,
};

/// The functions of `TEXT_READING_FUNCTIONS` that answer text, so a `character` compared with one is compared as text.
const TEXT_RETURNING_FUNCTIONS: [&str; 17] = [
    "btrim",
    "initcap",
    "left",
    "lower",
    "lpad",
    "ltrim",
    "md5",
    "repeat",
    "replace",
    "reverse",
    "right",
    "rpad",
    "rtrim",
    "split_part",
    "substr",
    "substring",
    "upper",
];

/// The functions whose `text` argument PostgreSQL 17 reads a `character` value into, without its trailing spaces, as an implicit cast does; the fallback answers a `character` value in one of these.
const TEXT_READING_FUNCTIONS: [&str; 23] = [
    "ascii",
    "btrim",
    "char_length",
    "character_length",
    "initcap",
    "left",
    "length",
    "lower",
    "lpad",
    "ltrim",
    "md5",
    "repeat",
    "replace",
    "reverse",
    "right",
    "rpad",
    "rtrim",
    "split_part",
    "starts_with",
    "strpos",
    "substr",
    "substring",
    "upper",
];

/// `statement` with the cast `padded_character_refusal` refuses it for cast again to `CHARACTER_REFUSAL_MARKER`, with the SQLSTATE and reason, which the type planner refuses it with when the fallback plans it; `statement` as it is when nothing is refused.
pub(crate) fn with_padding_refused(mut statement: Statement) -> Statement {
    let Some((refused, code, reason)) = padded_character_refusal(&statement) else {
        return statement;
    };
    let _ = visit_expressions_mut(&mut statement, |expression: &mut Expr| {
        if !std::ptr::eq(expression, refused) {
            return ControlFlow::Continue(());
        }
        *expression = Expr::Cast {
            kind: CastKind::Cast,
            expr: Box::new(expression.clone()),
            data_type: DataType::Custom(
                ObjectName::from(vec![Ident::new(CHARACTER_REFUSAL_MARKER)]),
                vec![code.to_owned(), reason.clone()],
            ),
            array: false,
            format: None,
        };
        ControlFlow::Break(())
    });
    statement
}

/// The cast `statement` is refused for, with the SQLSTATE and reason: a cast to a `character varying` or `character` of a length PostgreSQL refuses, 0 or past 10485760, with 22023; or a cast to a `character` used anywhere but where `read_as_text` finds it read as text, or as a whole outermost column of a query that does not order its rows, with 0A000. None otherwise.
fn padded_character_refusal(statement: &Statement) -> Option<(*const Expr, &'static str, String)> {
    let mut padded: Vec<(*const Expr, String)> = Vec::new();
    let mut length_refusal: Option<(*const Expr, String)> = None;
    let _ = visit_expressions(statement, |expression: &Expr| {
        if let Expr::Cast { data_type, .. } = expression {
            if let Some(refusal) = refused_length(data_type) {
                length_refusal.get_or_insert((std::ptr::from_ref(expression), refusal));
            }
            if matches!(bounded(data_type), Some((_, true))) {
                padded.push((std::ptr::from_ref(expression), expression.to_string()));
            }
        }
        ControlFlow::<()>::Continue(())
    });
    if let Some((cast, refusal)) = length_refusal {
        return Some((cast, INVALID_PARAMETER_VALUE, refusal));
    }
    if padded.is_empty() {
        return None;
    }
    let mut read: HashSet<*const Expr> = read_as_text(statement);
    if let Statement::Query(query) = statement
        && query.order_by.is_none()
        && let SetExpr::Select(select) = query.body.as_ref()
    {
        for item in &select.projection {
            if let SelectItem::UnnamedExpr(column)
            | SelectItem::ExprWithAlias { expr: column, .. } = item
            {
                read.insert(column);
            }
        }
    }
    let (cast, kept): (*const Expr, String) =
        padded.into_iter().find(|(cast, _)| !read.contains(cast))?;
    Some((
        cast,
        FEATURE_NOT_SUPPORTED,
        format!(
            "sqlmetric dev cannot keep the trailing spaces of a character value where this statement uses {kept}; this statement is refused"
        ),
    ))
}

/// PostgreSQL's message for a cast to a `character varying` or `character` of `data_type`'s length, when it refuses that length.
fn refused_length(data_type: &DataType) -> Option<String> {
    let (size, type_name): (u64, &str) = match data_type {
        DataType::Varchar(Some(CharacterLength::IntegerLength { length, .. }))
        | DataType::CharacterVarying(Some(CharacterLength::IntegerLength { length, .. }))
        | DataType::CharVarying(Some(CharacterLength::IntegerLength { length, .. })) => {
            (*length, "varchar")
        }
        DataType::Char(Some(CharacterLength::IntegerLength { length, .. }))
        | DataType::Character(Some(CharacterLength::IntegerLength { length, .. })) => {
            (*length, "char")
        }
        DataType::Custom(name, modifiers) if bpchar(name) => match modifiers.as_slice() {
            [modifier] => match modifier.parse::<u64>() {
                Ok(length) => (length, "char"),
                Err(_) => return None,
            },
            _ => return None,
        },
        _ => return None,
    };
    match size {
        0 => Some(format!("length for type {type_name} must be at least 1")),
        long if long > MAX_CHARACTER_LENGTH => Some(format!(
            "length for type {type_name} cannot exceed {MAX_CHARACTER_LENGTH}"
        )),
        _ => None,
    }
}

/// The expressions of `statement` PostgreSQL reads as text when they are `character` values: each operand of `||`; each operand of a cast `reads_trimmed` finds; each argument of one of `TEXT_READING_FUNCTIONS`, `trim`, `substring` and `position`; and each operand of a comparison `compared_as_text` finds.
fn read_as_text(statement: &Statement) -> HashSet<*const Expr> {
    let mut read: HashSet<*const Expr> = HashSet::new();
    let _ = visit_expressions(statement, |expression: &Expr| {
        let operands: Vec<&Expr> = match expression {
            Expr::BinaryOp {
                left,
                op: BinaryOperator::StringConcat,
                right,
            } => vec![left, right],
            Expr::BinaryOp { left, op, right } if comparison(op) => [(left, right), (right, left)]
                .into_iter()
                .filter(|(_, other)| compared_as_text(other))
                .map(|(operand, _)| operand.as_ref())
                .collect(),
            Expr::Cast {
                expr: operand,
                data_type,
                ..
            } if reads_trimmed(data_type) => vec![operand],
            Expr::Function(function) if named_in(function, &TEXT_READING_FUNCTIONS) => {
                match &function.args {
                    FunctionArguments::List(list) => list
                        .args
                        .iter()
                        .filter_map(|argument: &FunctionArg| match argument {
                            FunctionArg::Unnamed(FunctionArgExpr::Expr(argument)) => Some(argument),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                }
            }
            Expr::Trim {
                expr, trim_what, ..
            } => std::iter::once(expr.as_ref())
                .chain(trim_what.as_deref())
                .collect(),
            Expr::Substring { expr, .. } => vec![expr],
            Expr::Position { expr, r#in } => vec![expr, r#in],
            _ => Vec::new(),
        };
        read.extend(
            operands
                .into_iter()
                .map(|operand: &Expr| std::ptr::from_ref(unnested(operand))),
        );
        ControlFlow::<()>::Continue(())
    });
    read
}

/// Whether `op` is one of the comparisons PostgreSQL resolves for a `character` against text as one over text.
fn comparison(op: &BinaryOperator) -> bool {
    matches!(
        op,
        BinaryOperator::Eq
            | BinaryOperator::NotEq
            | BinaryOperator::Lt
            | BinaryOperator::LtEq
            | BinaryOperator::Gt
            | BinaryOperator::GtEq
    )
}

/// Whether a `character` compared with `other` is compared as PostgreSQL compares text, the comparison answering the same for its value without trailing spaces: when `other` is a `character` too, a cast to text or `name`, text joined by `||`, a call of one of `TEXT_RETURNING_FUNCTIONS`, or an untyped literal that does not end in a space, which PostgreSQL reads as a `character`. Against anything else, such as a `character varying`, whose trailing spaces a `character` comparison ignores, or a column whose type the statement does not show, it is not.
fn compared_as_text(other: &Expr) -> bool {
    match unnested(other) {
        Expr::Cast { data_type, .. } => {
            matches!(bounded(data_type), Some((_, true)))
                || matches!(data_type, DataType::Text)
                || matches!(data_type, DataType::Custom(name, modifiers) if modifiers.is_empty() && name.to_string().eq_ignore_ascii_case(NAME_TYPE))
        }
        Expr::Value(ValueWithSpan {
            value:
                Value::SingleQuotedString(text)
                | Value::EscapedStringLiteral(text)
                | Value::NationalStringLiteral(text),
            ..
        }) => !text.ends_with(' '),
        Expr::Value(ValueWithSpan {
            value: Value::DollarQuotedString(quoted),
            ..
        }) => !quoted.value.ends_with(' '),
        Expr::Value(ValueWithSpan {
            value: Value::Null, ..
        }) => true,
        Expr::BinaryOp {
            op: BinaryOperator::StringConcat,
            ..
        } => true,
        Expr::Function(function) => named_in(function, &TEXT_RETURNING_FUNCTIONS),
        _ => false,
    }
}

/// Whether PostgreSQL casts a `character` to `data_type` from its value without trailing spaces, or from a text the type's input reads the same with them: text, `character varying`, `name`, a `character` of a length, a number, a boolean, a date, a time, a timestamp or an interval. A bare `bpchar`, `bytea`, `json` or another type keeps them.
fn reads_trimmed(data_type: &DataType) -> bool {
    matches!(bounded(data_type), Some((Some(_), _)))
        || matches!(
            data_type,
            DataType::Text
                | DataType::Varchar(_)
                | DataType::CharacterVarying(_)
                | DataType::CharVarying(_)
                | DataType::Int2(_)
                | DataType::SmallInt(_)
                | DataType::Int(_)
                | DataType::Int4(_)
                | DataType::Integer(_)
                | DataType::Int8(_)
                | DataType::BigInt(_)
                | DataType::Numeric(_)
                | DataType::Decimal(_)
                | DataType::Dec(_)
                | DataType::Real
                | DataType::Float(_)
                | DataType::Float4
                | DataType::Float8
                | DataType::Double(_)
                | DataType::DoublePrecision
                | DataType::Bool
                | DataType::Boolean
                | DataType::Date
                | DataType::Time(..)
                | DataType::Timestamp(..)
                | DataType::Interval { .. }
        )
        || matches!(data_type, DataType::Custom(name, modifiers) if modifiers.is_empty() && name.to_string().eq_ignore_ascii_case(NAME_TYPE))
}

/// Whether `function` is one of `names`, by its name.
fn named_in(function: &Function, names: &[&str]) -> bool {
    matches!(
        function.name.0.last(),
        Some(ObjectNamePart::Identifier(name))
            if names.contains(&name.value.to_ascii_lowercase().as_str())
    )
}

/// `expression` without the parentheses around it.
fn unnested(expression: &Expr) -> &Expr {
    match expression {
        Expr::Nested(inner) => unnested(inner),
        _ => expression,
    }
}
