//! An expression of SQLBabel's PostgreSQL tree bound to PostgreSQL 17's types, as PostgreSQL's parse analysis binds it: literals typed, operators and functions resolved, arguments coerced, untyped parameters given the type their context asks for.

use std::sync::Arc;

use crate::constants::{
    ARRAY_SUBQUERY, BINARY_OPERANDS, GENERATE_SUBSCRIPTS, GREATEST, IN_ARRAY_ITEMS,
    INDETERMINATE_DATATYPE, INFORMATION_SCHEMA, INVALID_PARAMETER_VALUE, JSON_BUILD_OBJECT,
    KEYWORD_FUNCTIONS, MAKE_INTERVAL, MAKE_INTERVAL_PARAMETERS, MAX_CHARACTER_LENGTH,
    NUMERIC_MAX_PRECISION, NUMERIC_VALUE_OUT_OF_RANGE, PG_ATTRIBUTE, PG_CATALOG, PG_EXPANDARRAY,
    PG_TYPE, PG_TYPEOF, REGISTER_FUNCTIONS, ROW_CONSTRUCTOR, TRUE_TYPE_ID, TRUE_TYPE_MODIFIER,
    UNNEST, VARHDRSZ,
};
use crate::errors::EngineError;
use sqlbabel_syntax::Expression;
use sqlbabel_syntax::expressions::functions::models::Operator;
use sqlbabel_syntax::expressions::names::models::{Literal, Star};
use sqlbabel_syntax::expressions::operators::models::{
    CollationExpr, NamedArgSeparator, QuantifiedOp,
};
use sqlbabel_syntax::expressions::types::models::DataType;

use crate::bind::_helpers::relations::catalog::catalog;
use crate::bind::_helpers::relations::set_projection::refuse_set_returning;
use crate::bind::_helpers::scalars::aggregate_calls::aggregate_function;
use crate::bind::_helpers::scalars::coercion::{castable, common_type, implicit, resolve};
use crate::bind::_helpers::scalars::column_names::identifier_name;
use crate::bind::_helpers::scalars::reg_types::{reg_kind, split_identifiers};
use crate::bind::models::{
    AggregateCall, AggregateContext, Binder, Bound, DomainCheck, Expr, External, Op, ScopeColumn,
    TrueType, TypeOf, Unbound,
};
use crate::execute::types::{CatalogFunction, ObjectKind};
use crate::values::main::formatted_fields::formatted_fields;
use crate::values::main::numeric_typmod::numeric_typmod;
use crate::values::main::typed_from_text::typed_from_text;
use crate::values::main::zone_named::zone_named;
use crate::values::models::{CatalogType, Domain, PgType, Session, SqlType, Value, Zone};
use sqlbabel_syntax::expressions::functions::models::SetQuantifier;

/// A type without a type modifier.
pub(crate) fn plain(pg_type: PgType) -> SqlType {
    SqlType {
        pg_type,
        typmod: -1,
        domain: None,
    }
}

/// `expr`, a bound expression of `pg_type`.
pub(crate) fn bound(expr: Expr, pg_type: PgType) -> Bound {
    Bound {
        expr,
        sql_type: plain(pg_type),
    }
}

/// Whether `args` is a lone unqualified `*`, as `count(*)` reads its rows.
pub(crate) fn star_only(args: &[Expression]) -> bool {
    matches!(args, [Expression::Star(star)]
        if star.table.is_none()
            && star.ilike.is_none()
            && star.except.is_none()
            && star.replace.is_none()
            && star.rename.is_none()
            && star.qualified.is_none())
}

/// `expression` without the parentheses around it.
fn unwrapped(expression: &Expression) -> &Expression {
    match expression {
        Expression::Paren(paren) => unwrapped(&paren.this),
        other => other,
    }
}

/// A numeric literal, its sign flipped first when `negated` as PostgreSQL's grammar folds a minus into a constant: an integer as `integer` when it fits, else `bigint`, else `numeric`; a number with a point or an exponent as `numeric`. A quoted string is untyped.
fn bind_literal(literal: &Literal, negated: bool, session: &Session) -> Result<Bound, Unbound> {
    match literal {
        Literal::Number(text) => {
            let text: String = match negated {
                true => format!("-{text}"),
                false => text.clone(),
            };
            let integer: bool =
                !text.contains(['.', 'e', 'E']) || text.to_ascii_lowercase().contains("0x");
            let candidates: &[PgType] = match integer {
                true => &[PgType::Int4, PgType::Int8, PgType::Numeric],
                false => &[PgType::Numeric],
            };
            for pg_type in candidates {
                match typed_from_text(&text, *pg_type, session) {
                    Ok(value) => return Ok(bound(Expr::Constant(value), *pg_type)),
                    Err(Some(error)) if error.code == NUMERIC_VALUE_OUT_OF_RANGE => continue,
                    Err(_) => return Err(Unbound::Unsupported),
                }
            }
            Err(Unbound::Unsupported)
        }
        Literal::String(text) | Literal::EscapeString(text) | Literal::DollarString(text) => Ok(
            bound(Expr::Constant(Value::Text(text.clone())), PgType::Unknown),
        ),
        _ => Err(Unbound::Unsupported),
    }
}

/// Whether a `timezone` call's zone is one the engine reads as PostgreSQL does: an interval, NULL, or a constant naming a fixed abbreviation, an IANA zone or a POSIX offset. A zone known only when the statement runs is refused, so a name the engine does not read is never refused.
fn known_zone(zone: &Bound) -> bool {
    match (&zone.expr, zone.sql_type.pg_type) {
        (_, PgType::Interval) | (Expr::Constant(Value::Null), _) => true,
        (Expr::Constant(Value::Text(name)), _) => zone_named(name).is_some(),
        _ => false,
    }
}

/// Whether `to_date` or `to_timestamp` reads with `template` in the engine: a constant the engine reads, or NULL; any other template is refused.
fn template_read_by_engine(template: &Bound) -> bool {
    match &template.expr {
        Expr::Constant(Value::Null) => true,
        Expr::Constant(Value::Text(template)) => formatted_fields("", template).is_some(),
        _ => false,
    }
}

/// The type a cast names, with its modifier: `boolean`, the integers, `real` and `double precision`, `numeric` with or without a precision and scale, `text`, `date`, `time`, `timestamp`, `timestamptz` and `interval` without a precision or fields, and `name`, `oid` and `"char"`, quoted or not as PostgreSQL folds them.
pub(crate) fn sql_type(data_type: &DataType) -> Result<SqlType, Unbound> {
    match data_type {
        DataType::Boolean => Ok(plain(PgType::Bool)),
        DataType::SmallInt { length: None, .. } => Ok(plain(PgType::Int2)),
        DataType::Int { length: None, .. } => Ok(plain(PgType::Int4)),
        DataType::BigInt { length: None, .. } => Ok(plain(PgType::Int8)),
        DataType::Float {
            precision: None,
            scale: None,
            real_spelling: true,
        } => Ok(plain(PgType::Float4)),
        DataType::Double {
            precision: None,
            scale: None,
        } => Ok(plain(PgType::Float8)),
        DataType::Decimal {
            precision: None,
            scale: None,
            ..
        } => Ok(plain(PgType::Numeric)),
        DataType::Decimal {
            precision: Some(precision),
            scale,
            ..
        } => {
            let precision: i32 = i32::try_from(*precision).map_err(|_| Unbound::Unsupported)?;
            let scale: i32 = i32::try_from(scale.unwrap_or(0)).map_err(|_| Unbound::Unsupported)?;
            match (1..=NUMERIC_MAX_PRECISION).contains(&precision) && scale <= NUMERIC_MAX_PRECISION
            {
                true => Ok(SqlType {
                    pg_type: PgType::Numeric,
                    typmod: numeric_typmod(precision, scale),
                    domain: None,
                }),
                false => Err(Unbound::Unsupported),
            }
        }
        DataType::Text => Ok(plain(PgType::Text)),
        DataType::VarChar { length: None, .. } => Ok(plain(PgType::Varchar)),
        DataType::VarChar {
            length: Some(length),
            ..
        } => bounded_characters(PgType::Varchar, *length),
        DataType::Char {
            length: Some(length),
            empty_length: false,
        } => bounded_characters(PgType::Bpchar, *length),
        DataType::Date => Ok(plain(PgType::Date)),
        DataType::Time {
            precision: None,
            timezone: false,
            ..
        } => Ok(plain(PgType::Time)),
        DataType::Timestamp {
            precision: None,
            timezone,
            ..
        } => Ok(plain(match timezone {
            true => PgType::TimestampTz,
            false => PgType::Timestamp,
        })),
        DataType::Interval {
            unit: None,
            to: None,
        } => Ok(plain(PgType::Interval)),
        DataType::Array {
            element_type,
            dimension: None,
        } => match sql_type(element_type)? {
            SqlType {
                pg_type,
                typmod: -1,
                ..
            } => pg_type.array_type().map(plain).ok_or(Unbound::Unsupported),
            _ => Err(Unbound::Unsupported),
        },
        DataType::Custom { name } => match split_identifiers(name).as_deref() {
            Some([name]) => name_type(name),
            Some([schema, name]) if schema == PG_CATALOG => name_type(name),
            _ => None,
        }
        .map(plain)
        .ok_or(Unbound::Unsupported),
        _ => Err(Unbound::Unsupported),
    }
}

/// The `information_schema` domain `data_type` names, qualified by its schema, as PostgreSQL finds it with `information_schema` off the search path.
pub(crate) fn information_schema_domain(data_type: &DataType) -> Option<Domain> {
    match data_type {
        DataType::Custom { name } => match split_identifiers(name).as_deref() {
            Some([schema, name]) if schema == INFORMATION_SCHEMA => Domain::named(name),
            _ => None,
        },
        _ => None,
    }
}

/// The type a type name SQLBabel keeps as written names, folded as PostgreSQL folds it: `"char"`, `name`, `bpchar`, `oid` or a reg type.
fn name_type(name: &str) -> Option<PgType> {
    Some(match name {
        "char" => PgType::Char,
        "name" => PgType::Name,
        "bpchar" => PgType::Bpchar,
        "oid" => PgType::Oid,
        "int2vector" => PgType::Int2Vector,
        "oidvector" => PgType::OidVector,
        "regproc" => PgType::Catalog(CatalogType::RegProc),
        "regprocedure" => PgType::Catalog(CatalogType::RegProcedure),
        "regclass" => PgType::Catalog(CatalogType::RegClass),
        "regtype" => PgType::Catalog(CatalogType::RegType),
        "regnamespace" => PgType::Catalog(CatalogType::RegNamespace),
        _ => return None,
    })
}

/// `pg_type`, `character varying` or `character`, of `length` characters, its modifier counting the header's bytes as PostgreSQL's does; a length outside 1 to 10485760 refused with 22023, as `anychar_typmodin` refuses it.
fn bounded_characters(pg_type: PgType, length: u32) -> Result<SqlType, Unbound> {
    let type_name: &str = match pg_type {
        PgType::Bpchar => "char",
        _ => "varchar",
    };
    let refused = |rule: &str| {
        Unbound::Refused(EngineError::new(
            INVALID_PARAMETER_VALUE,
            format!("length for type {type_name} {rule}"),
        ))
    };
    match u64::from(length) {
        0 => Err(refused("must be at least 1")),
        long if long > MAX_CHARACTER_LENGTH => {
            Err(refused(&format!("cannot exceed {MAX_CHARACTER_LENGTH}")))
        }
        _ => Ok(SqlType {
            pg_type,
            typmod: i32::try_from(length).map_err(|_| Unbound::Unsupported)? + VARHDRSZ,
            domain: None,
        }),
    }
}

/// `value` cast to `target`'s modifier when it has one.
fn with_typmod(value: Bound, target: SqlType) -> Result<Bound, Unbound> {
    match target.typmod {
        -1 => Ok(value),
        _ => Ok(Bound {
            expr: Expr::Cast(Box::new(value)),
            sql_type: target,
        }),
    }
}

impl Binder<'_> {
    /// `expression` bound, its untyped parameters' types settled as their context asks.
    pub(crate) fn bind_expression(&mut self, expression: &Expression) -> Result<Bound, Unbound> {
        match expression {
            Expression::Paren(paren) => self.bind_expression(&paren.this),
            Expression::Column(column) if !column.join_mark && column.position.is_none() => self
                .scope_column(
                    None,
                    column.table.as_ref().map(identifier_name).as_deref(),
                    &identifier_name(&column.name),
                ),
            Expression::Dot(dot) => match &dot.this {
                Expression::Column(column) if !column.join_mark && column.position.is_none() => {
                    let schema: Option<String> = column.table.as_ref().map(identifier_name);
                    self.scope_column(
                        Some(schema.as_deref().ok_or(Unbound::Unsupported)?),
                        Some(&identifier_name(&column.name)),
                        &identifier_name(&dot.field),
                    )
                }
                Expression::Paren(paren) => self.bind_field_select(&paren.this, &dot.field),
                _ => Err(Unbound::Unsupported),
            },
            Expression::Literal(literal) => bind_literal(literal, false, &self.session),
            Expression::Neg(unary) => match unwrapped(&unary.this) {
                Expression::Literal(literal) if matches!(**literal, Literal::Number(_)) => {
                    bind_literal(literal, true, &self.session)
                }
                _ => self.operator_call("unary -", &[&unary.this]),
            },
            Expression::Pos(unary) => self.operator_call("unary +", &[&unary.this]),
            Expression::BitwiseNot(unary) => self.operator_call("~", &[&unary.this]),
            Expression::Boolean(literal) => Ok(bound(
                Expr::Constant(Value::Bool(literal.value)),
                PgType::Bool,
            )),
            Expression::Null(_) => Ok(bound(Expr::Constant(Value::Null), PgType::Unknown)),
            Expression::Parameter(parameter) => {
                let index: usize = match (parameter.index.map(usize::try_from), &parameter.name) {
                    (Some(Ok(number)), None) if number >= 1 => number - 1,
                    _ => return Err(Unbound::Unsupported),
                };
                self.first_parameter = self.first_parameter.or(Some(index));
                if self.parameters.len() <= index {
                    self.parameters.resize(index + 1, None);
                }
                Ok(bound(
                    Expr::Parameter(index),
                    self.parameters[index].unwrap_or(PgType::Unknown),
                ))
            }
            Expression::Cast(cast) => {
                if let Some(domain) = information_schema_domain(&cast.to) {
                    return self.bind_domain_cast(&cast.this, domain);
                }
                let target: SqlType = self.cast_target(&cast.to)?;
                if let (Expression::ArrayFunc(array), PgType::Array(_)) =
                    (unwrapped(&cast.this), target.pg_type)
                {
                    let constructed: Bound =
                        self.bind_array_constructor(array, Some(target.pg_type))?;
                    return self.cast_to(constructed, target);
                }
                let input: Bound = self.bind_expression(&cast.this)?;
                let relabeled: bool = input.sql_type.domain.is_some() && target.domain.is_none();
                let cast: Bound = self.cast_to(input, target)?;
                Ok(match relabeled && !matches!(cast.expr, Expr::Cast(_)) {
                    true => Bound {
                        sql_type: cast.sql_type,
                        expr: Expr::Cast(Box::new(cast)),
                    },
                    false => cast,
                })
            }
            Expression::ArrayFunc(array) => self.bind_array_constructor(array, None),
            Expression::Subscript(_) | Expression::ArraySlice(_) => {
                self.bind_subscripts(expression)
            }
            Expression::Add(op) => self.operator_call("+", &[&op.left, &op.right]),
            Expression::Sub(op) => self.operator_call("-", &[&op.left, &op.right]),
            Expression::Mul(op) => self.operator_call("*", &[&op.left, &op.right]),
            Expression::Div(op) => self.operator_call("/", &[&op.left, &op.right]),
            Expression::Mod(op) => self.operator_call("%", &[&op.left, &op.right]),
            Expression::BitwiseAnd(op) => self.operator_call("&", &[&op.left, &op.right]),
            Expression::BitwiseOr(op) => self.operator_call("|", &[&op.left, &op.right]),
            Expression::BitwiseXor(op) => self.operator_call("#", &[&op.left, &op.right]),
            Expression::Eq(op) => self.operator_call("=", &[&op.left, &op.right]),
            Expression::Neq(op) => self.operator_call("<>", &[&op.left, &op.right]),
            Expression::Lt(op) => self.operator_call("<", &[&op.left, &op.right]),
            Expression::Lte(op) => self.operator_call("<=", &[&op.left, &op.right]),
            Expression::Gt(op) => self.operator_call(">", &[&op.left, &op.right]),
            Expression::Gte(op) => self.operator_call(">=", &[&op.left, &op.right]),
            Expression::Collation(collated) => self.bind_collation(collated),
            Expression::Operator(op) => self.bind_operator(op),
            Expression::And(op) | Expression::Or(op) => {
                let construct: &str = match expression {
                    Expression::And(_) => "AND",
                    _ => "OR",
                };
                let left: Bound = self.bind_expression(&op.left)?;
                let left: Bound = self.boolean(left)?;
                let left: Bound = self.set_free(left, construct)?;
                let right: Bound = self.bind_expression(&op.right)?;
                let right: Bound = self.boolean(right)?;
                let right: Bound = self.set_free(right, construct)?;
                let expr: Expr = match expression {
                    Expression::And(_) => Expr::And(Box::new(left), Box::new(right)),
                    _ => Expr::Or(Box::new(left), Box::new(right)),
                };
                self.simplified_connective(bound(expr, PgType::Bool))
            }
            Expression::Not(unary) => {
                let input: Bound = self.bind_expression(&unary.this)?;
                let input: Bound = self.boolean(input)?;
                let input: Bound = self.set_free(input, "NOT")?;
                Ok(bound(Expr::Not(Box::new(input)), PgType::Bool))
            }
            Expression::IsNull(is_null) => {
                let input: Bound = self.bind_expression(&is_null.this)?;
                let input: Bound = self.settled(input)?;
                Ok(bound(
                    Expr::IsNull(Box::new(input), is_null.not),
                    PgType::Bool,
                ))
            }
            Expression::IsTrue(is) | Expression::IsFalse(is) => {
                let input: Bound = self.bind_expression(&is.this)?;
                let truth: bool = matches!(expression, Expression::IsTrue(_));
                let construct: &str = match (is.not, truth) {
                    (false, true) => "IS TRUE",
                    (true, true) => "IS NOT TRUE",
                    (false, false) => "IS FALSE",
                    (true, false) => "IS NOT FALSE",
                };
                let input: Bound = self.boolean(input)?;
                let input: Bound = self.set_free(input, construct)?;
                Ok(bound(
                    Expr::IsTruth(Box::new(input), Some(truth), is.not),
                    PgType::Bool,
                ))
            }
            Expression::Is(op) => match &op.right {
                Expression::Var(var) if var.this.eq_ignore_ascii_case("unknown") => {
                    let input: Bound = self.bind_expression(&op.left)?;
                    let input: Bound = self.boolean(input)?;
                    let input: Bound = self.set_free(input, "IS UNKNOWN")?;
                    Ok(bound(
                        Expr::IsTruth(Box::new(input), None, false),
                        PgType::Bool,
                    ))
                }
                _ => Err(Unbound::Unsupported),
            },
            Expression::NullSafeEq(op) | Expression::NullSafeNeq(op) => {
                let equal: Bound = self.operator_call("=", &[&op.left, &op.right])?;
                let negated: bool = matches!(expression, Expression::NullSafeNeq(_));
                Ok(bound(
                    Expr::NotDistinct(Box::new(equal), negated),
                    PgType::Bool,
                ))
            }
            Expression::Between(between) => {
                let mut test: Bound =
                    self.bind_between(&between.this, &between.low, &between.high)?;
                if between.symmetric == Some(true) {
                    let reversed: Bound =
                        self.bind_between(&between.this, &between.high, &between.low)?;
                    test = bound(Expr::Or(Box::new(test), Box::new(reversed)), PgType::Bool);
                }
                Ok(match between.not {
                    true => bound(Expr::Not(Box::new(test)), PgType::Bool),
                    false => test,
                })
            }
            Expression::In(in_list) if in_list.query.is_some() && in_list.unnest.is_none() => {
                match &in_list.query {
                    Some(query) if in_list.expressions.is_empty() => {
                        self.bind_any_sublink(&in_list.this, query, in_list.not)
                    }
                    _ => Err(Unbound::Unsupported),
                }
            }
            Expression::In(in_list) => self.bind_in_list(in_list),
            Expression::Case(case) => self.bind_case(case),
            Expression::Function(function) => self.bind_function(function),
            Expression::AggregateFunction(call) => self.bind_aggregate_function(call),
            Expression::WindowFunction(call) => self.bind_window_call(call),
            Expression::Subquery(_) => self.bind_scalar_sublink(expression),
            Expression::Exists(exists) => self.bind_exists(&exists.this, exists.not),
            Expression::Any(quantified) | Expression::All(quantified)
                if !is_query(&quantified.subquery) =>
            {
                let op: &QuantifiedOp = quantified.op.as_ref().ok_or(Unbound::Unsupported)?;
                let all: bool = matches!(expression, Expression::All(_));
                self.bind_array_compare(&quantified.this, op, &quantified.subquery, all)
            }
            Expression::Any(quantified) if matches!(quantified.op, Some(QuantifiedOp::Eq)) => {
                self.bind_any_sublink(&quantified.this, &quantified.subquery, false)
            }
            Expression::Concat(op) => self.bind_text_concat(&op.left, &op.right),
            Expression::Like(like) => self.bind_like(like, false),
            Expression::ILike(like) => self.bind_like(like, true),
            Expression::SimilarTo(similar) => self.bind_similar_to(similar),
            Expression::AtTimeZone(at) => {
                let zone: Bound = self.bind_expression(&at.zone)?;
                let this: Bound = self.bind_expression(&at.this)?;
                self.call("timezone", vec![zone, this], false)
            }
            _ => Err(Unbound::Unsupported),
        }
    }

    /// `input` cast to `target` as `CAST` and `::` cast it: an untyped literal read by the type's input function, an untyped parameter given the type, a reg type read as `reg_cast` reads it, anything else cast when PostgreSQL casts it and the engine computes the cast.
    pub(crate) fn cast_to(&mut self, input: Bound, target: SqlType) -> Result<Bound, Unbound> {
        if let Some(kind) = reg_kind(target.pg_type)
            && input.sql_type.pg_type != target.pg_type
        {
            return self.reg_cast(input, kind);
        }
        if let PgType::Array(element) = target.pg_type
            && let Some(kind) = reg_kind(*element)
            && let (Expr::Constant(Value::Text(text)), PgType::Unknown) =
                (&input.expr, input.sql_type.pg_type)
        {
            return self.reg_array(text, kind);
        }
        match (&input.expr, input.sql_type.pg_type) {
            (Expr::Constant(Value::Text(text)), PgType::Unknown) => {
                let value: Value = typed_from_text(text, target.pg_type, &self.session)
                    .map_err(|failure| failure.map_or(Unbound::Unsupported, Unbound::Refused))?;
                with_typmod(bound(Expr::Constant(value), target.pg_type), target)
            }
            (Expr::Constant(Value::Null), PgType::Unknown) => Ok(Bound {
                expr: Expr::Constant(Value::Null),
                sql_type: target,
            }),
            (Expr::Parameter(index), PgType::Unknown) => {
                self.parameters[*index] = Some(target.pg_type);
                with_typmod(bound(Expr::Parameter(*index), target.pg_type), target)
            }
            (_, from)
                if from == target.pg_type && target.typmod == -1 && input.sql_type.typmod == -1 =>
            {
                Ok(Bound {
                    sql_type: target,
                    ..input
                })
            }
            (_, from) if castable(from, target.pg_type) => Ok(Bound {
                expr: Expr::Cast(Box::new(input)),
                sql_type: target,
            }),
            _ => Err(Unbound::Unsupported),
        }
    }

    /// `pg_typeof(args)`: the `regtype` of its one argument's type, a call over the argument, so the argument is computed, and raises its errors, wherever PostgreSQL computes or folds a function's argument. An untyped parameter is refused with 42P18, as nothing decides its type.
    fn type_of(&mut self, args: Vec<Bound>) -> Result<Bound, Unbound> {
        let [arg] = args.as_slice() else {
            return Err(Unbound::Unsupported);
        };
        if let (Expr::Parameter(index), PgType::Unknown) = (&arg.expr, arg.sql_type.pg_type) {
            return Err(Unbound::Refused(EngineError::new(
                INDETERMINATE_DATATYPE,
                format!("could not determine data type of parameter ${}", index + 1),
            )));
        }
        let function: TypeOf = TypeOf(arg.sql_type);
        let sql_type: SqlType = function.result();
        Ok(Bound {
            expr: Expr::External(External(Arc::new(function)), args),
            sql_type,
        })
    }

    /// `input` coerced to `target` as PostgreSQL coerces a call's argument or a branch: an untyped input cast to it, a typed one cast when it casts implicitly; otherwise `Unsupported`.
    pub(crate) fn coerced(&mut self, input: Bound, target: SqlType) -> Result<Bound, Unbound> {
        match implicit(input.sql_type.pg_type, target.pg_type) {
            true => self.cast_to(input, target),
            false => Err(Unbound::Unsupported),
        }
    }

    /// `input` cast to `domain`: cast to the domain's base type and modifier, then checked against the domain's constraint when it has one, typed as the domain. An untyped parameter is `Unsupported`, as PostgreSQL types it as the domain itself, describes it by the domain's oid and checks its value when it is bound.
    fn bind_domain_cast(&mut self, input: &Expression, domain: Domain) -> Result<Bound, Unbound> {
        let input: Bound = self.bind_expression(input)?;
        if let (Expr::Parameter(_), PgType::Unknown) = (&input.expr, input.sql_type.pg_type) {
            return Err(Unbound::Unsupported);
        }
        let base: Bound = self.cast_to(input, domain.base())?;
        Ok(match domain.constraint() {
            Some(_) => Bound {
                expr: Expr::External(External(Arc::new(DomainCheck(domain))), vec![base]),
                sql_type: domain.sql_type(),
            },
            None => Bound {
                sql_type: domain.sql_type(),
                ..base
            },
        })
    }

    /// `information_schema._pg_truetypid(a.*, t.*)`, or `_pg_truetypmod` when `modifier`, over the whole rows of a `pg_attribute` relation `a` and a `pg_type` relation `t` of the query being bound, bound as PostgreSQL 17's SQL body over them computes it: `t`'s base type, or its modifier, when `t` is a domain, else `a`'s own. The function is strict, so it answers NULL when either row is an outer join's missing row, which alone has a NULL `oid` or `attrelid`. Any other argument, such as a subquery's row, which PostgreSQL types as `record` and refuses, is `Unsupported`.
    pub(crate) fn bind_true_type(
        &mut self,
        args: &[Expression],
        modifier: bool,
    ) -> Result<Bound, Unbound> {
        let [Expression::Star(attribute), Expression::Star(pg_type)] = args else {
            return Err(Unbound::Unsupported);
        };
        if !self.var_constants.is_empty() && self.aggregates != AggregateContext::Nested {
            return Err(Unbound::Unsupported);
        }
        let row = |star: &Star, table: &str| -> Option<String> {
            let name: String = identifier_name(star.table.as_ref()?);
            let plain_star: bool = star.ilike.is_none()
                && star.except.is_none()
                && star.replace.is_none()
                && star.rename.is_none();
            let columns: Vec<&ScopeColumn> = self
                .scope
                .iter()
                .filter(|column| column.relation.as_deref() == Some(name.as_str()))
                .collect();
            (plain_star
                && !columns.is_empty()
                && columns
                    .iter()
                    .all(|column| column.row_type.as_deref() == Some(table)))
            .then(|| format!("\"{}\"", name.replace('"', "\"\"")))
        };
        let (Some(a), Some(t)) = (row(attribute, PG_ATTRIBUTE), row(pg_type, PG_TYPE)) else {
            return Err(Unbound::Unsupported);
        };
        let (base, own) = match modifier {
            false => ("typbasetype", "atttypid"),
            true => ("typtypmod", "atttypmod"),
        };
        let body: String = format!(
            "SELECT CASE WHEN {t}.oid IS NULL OR {a}.attrelid IS NULL THEN NULL WHEN {t}.typtype = 'd' THEN {t}.{base} ELSE {a}.{own} END"
        );
        let parsed = sqlbabel_syntax_postgres::parse(&body).map_err(|_| Unbound::Unsupported)?;
        match parsed.statements.as_slice() {
            [Expression::Select(select)] if parsed.gaps.is_empty() => {
                match select.expressions.as_slice() {
                    [case] => {
                        let body: Bound = self.bind_expression(case)?;
                        let sql_type: SqlType = body.sql_type;
                        let name: &'static str = match modifier {
                            false => TRUE_TYPE_ID,
                            true => TRUE_TYPE_MODIFIER,
                        };
                        Ok(Bound {
                            expr: Expr::External(
                                External(Arc::new(TrueType { name, sql_type })),
                                vec![body],
                            ),
                            sql_type,
                        })
                    }
                    _ => Err(Unbound::Unsupported),
                }
            }
            _ => Err(Unbound::Unsupported),
        }
    }

    /// `collated`, a text value under a collation, as the value itself when the collation is `default`, `C` or `POSIX`, in which the engine compares text; `Unsupported` for another collation, a value of another type, or a collation other than the one the statement names first, since PostgreSQL rejects two explicit collations meeting in one expression.
    fn bind_collation(&mut self, collated: &CollationExpr) -> Result<Bound, Unbound> {
        let collation: &str = collated
            .collation
            .strip_prefix(&format!("{PG_CATALOG}."))
            .unwrap_or(&collated.collation)
            .trim_matches('"');
        let input: Bound = self.bind_expression(&collated.this)?;
        let text: bool = matches!(
            input.sql_type.pg_type,
            PgType::Text | PgType::Varchar | PgType::Name | PgType::Unknown
        );
        if !(text && matches!(collation, "default" | "C" | "POSIX")) {
            return Err(Unbound::Unsupported);
        }
        match self.collation.get_or_insert_with(|| collation.to_owned()) {
            named if named == collation => Ok(input),
            _ => Err(Unbound::Unsupported),
        }
    }

    /// `op`, an operator written as itself or as `OPERATOR(pg_catalog.op)`: the comparisons, as drivers such as tokio-postgres write their catalog lookups, the bitwise, shift and `LIKE` operators, and the regular expression matches; `Unsupported` for another.
    fn bind_operator(&mut self, op: &Operator) -> Result<Bound, Unbound> {
        let Some(Expression::Identifier(symbol)) = op.operator.as_deref() else {
            return Err(Unbound::Unsupported);
        };
        let name: &str = symbol
            .name
            .strip_prefix(&format!("{PG_CATALOG}."))
            .unwrap_or(&symbol.name);
        match name {
            name @ ("=" | "<>" | "<" | "<=" | ">" | ">=" | "^" | "&" | "|" | "#" | "<<" | ">>"
            | "~~" | "~~*") => self.operator_call(name, &[&op.this, &op.expression]),
            name @ ("~" | "~*" | "!~" | "!~*") => {
                self.bind_regex_match(name, &op.this, &op.expression)
            }
            _ => Err(Unbound::Unsupported),
        }
    }
    /// `input` as a `boolean` condition: an untyped literal or parameter read as one, a `boolean` as it is.
    fn boolean(&mut self, input: Bound) -> Result<Bound, Unbound> {
        match input.sql_type.pg_type {
            PgType::Bool | PgType::Unknown => self.cast_to(input, plain(PgType::Bool)),
            _ => Err(Unbound::Unsupported),
        }
    }

    /// `input` with its type settled: an untyped literal read as `text`, as PostgreSQL resolves one with no context; an untyped parameter is `Unsupported`, since PostgreSQL cannot type it.
    fn settled(&mut self, input: Bound) -> Result<Bound, Unbound> {
        match (&input.expr, input.sql_type.pg_type) {
            (Expr::Parameter(_), PgType::Unknown) => Err(Unbound::Unsupported),
            (_, PgType::Unknown) => self.cast_to(input, plain(PgType::Text)),
            _ => Ok(input),
        }
    }

    /// The operator `name` over `operands`, resolved as PostgreSQL resolves it, each operand coerced to the type the operator takes, except integer and float widths the operator takes mixed.
    fn operator_call(&mut self, name: &str, operands: &[&Expression]) -> Result<Bound, Unbound> {
        let args: Vec<Bound> = operands
            .iter()
            .map(|operand| self.bind_expression(operand))
            .collect::<Result<_, _>>()?;
        self.call(name, args, operands.len() == BINARY_OPERANDS)
    }

    /// The call `name` over the bound `args`, resolved and coerced; a comparison of two `character` values compares them as text without their trailing spaces, as `bpcharcmp` does in the C collation.
    pub(crate) fn call(
        &mut self,
        name: &str,
        args: Vec<Bound>,
        binary_operator: bool,
    ) -> Result<Bound, Unbound> {
        if let Some(comparison) = self.array_comparison(name, &args) {
            return comparison;
        }
        let types: Vec<PgType> = args.iter().map(|arg| arg.sql_type.pg_type).collect();
        let signature = resolve(name, &types, binary_operator)?;
        let trimmed: bool = signature.args == [PgType::Bpchar, PgType::Bpchar];
        let args: Vec<Bound> = args
            .into_iter()
            .zip(&signature.args)
            .map(|(arg, takes)| {
                let arg: Bound = self.coerced(arg, plain(*takes))?;
                match trimmed {
                    true => self.cast_to(arg, plain(PgType::Text)),
                    false => Ok(arg),
                }
            })
            .collect::<Result<_, _>>()?;
        if signature.op == Op::AtTimeZone && !known_zone(&args[0]) {
            return Err(Unbound::Unsupported);
        }
        if signature.op == Op::ToChar && self.zone_text_unknown(&args) {
            return Err(Unbound::Unsupported);
        }
        if matches!(signature.op, Op::ToDate | Op::ToTimestampText)
            && !template_read_by_engine(&args[1])
        {
            return Err(Unbound::Unsupported);
        }
        Ok(bound(Expr::Call(signature.op, args), signature.result))
    }

    /// Whether `to_char(args)` could write a zone's abbreviation the session does not hold: a `timestamptz` under a fixed-offset `TimeZone`, whose abbreviation PostgreSQL takes from the setting's text, written with a pattern that is not a constant or names a zone.
    fn zone_text_unknown(&self, args: &[Bound]) -> bool {
        let fixed: bool = matches!(self.session.time_zone, Some(Zone::Fixed(_)));
        let names_zone: bool = match &args[1].expr {
            Expr::Constant(Value::Text(pattern)) => pattern.to_ascii_lowercase().contains("tz"),
            _ => true,
        };
        args[0].sql_type.pg_type == PgType::TimestampTz && fixed && names_zone
    }

    /// `left IN (list)` or `NOT IN`, as PostgreSQL 17's `transformAExprIn` reads it: two or more items that name no column of this query, a pulled-up subquery's column counted as one, are coerced to the common type of `left` and them, and each compared to `left`, uncoerced, with the `=` resolved for `left` and that type, as PostgreSQL builds `= ANY` over an array of them; every other item, and every item when those have no common type, is compared with the `=` resolved for `left` and it alone, as PostgreSQL then builds an `OR` of comparisons.
    fn bind_in_list(
        &mut self,
        in_list: &sqlbabel_syntax::expressions::operators::models::In,
    ) -> Result<Bound, Unbound> {
        if in_list.query.is_some() || in_list.unnest.is_some() || in_list.expressions.is_empty() {
            return Err(Unbound::Unsupported);
        }
        let left: Bound = self.bind_expression(&in_list.this)?;
        let level: usize = self.outer.len();
        let mut constants: Vec<Bound> = Vec::new();
        let mut columns: Vec<Bound> = Vec::new();
        for item in &in_list.expressions {
            let read: usize = self.read_levels.len();
            let item: Bound = self.bind_expression(item)?;
            match self.read_levels[read..].contains(&level) {
                true => columns.push(item),
                false => constants.push(item),
            }
        }
        let mut comparisons: Vec<Bound> = Vec::new();
        let apart: Vec<Bound> = match self.in_common_type(&left, &constants)? {
            Some(common) => {
                for item in constants {
                    let item: Bound = self.coerced(item, common)?;
                    comparisons.push(self.call("=", vec![left.clone(), item], true)?);
                }
                columns
            }
            None => constants.into_iter().chain(columns).collect(),
        };
        for item in apart {
            comparisons.push(self.call("=", vec![left.clone(), item], true)?);
        }
        Ok(bound(Expr::InList(comparisons, in_list.not), PgType::Bool))
    }

    /// The common type `left` and `constants` are compared in as one `= ANY`: none for fewer than two constants, or when they have none.
    fn in_common_type(
        &self,
        left: &Bound,
        constants: &[Bound],
    ) -> Result<Option<SqlType>, Unbound> {
        if constants.len() < IN_ARRAY_ITEMS {
            return Ok(None);
        }
        let types: Vec<SqlType> = std::iter::once(left)
            .chain(constants)
            .map(|each| each.sql_type)
            .collect();
        match common_type(&types, "IN") {
            Ok(common) => Ok(Some(plain(common.pg_type))),
            Err(Unbound::Refused(_)) => Ok(None),
            Err(unsupported) => Err(unsupported),
        }
    }

    /// A `CASE`, simple or searched, as a searched `CASE` over the common type of its results, its `ELSE` result first, as PostgreSQL reads them, an `information_schema` domain dropped with its type modifier without an `ELSE`, whose implicit NULL is untyped; a simple `CASE`'s operand is compared to each `WHEN` value with `=`.
    fn bind_case(
        &mut self,
        case: &sqlbabel_syntax::expressions::operators::models::Case,
    ) -> Result<Bound, Unbound> {
        let mut conditions: Vec<Bound> = Vec::new();
        let mut results: Vec<Bound> = Vec::new();
        for (when, then) in &case.whens {
            let condition: Bound = match &case.operand {
                Some(operand) => self.operator_call("=", &[operand, when])?,
                None => {
                    let when: Bound = self.bind_expression(when)?;
                    let when: Bound = self.set_free(when, "CASE/WHEN")?;
                    self.boolean(when)?
                }
            };
            conditions.push(condition);
            results.push(self.bind_expression(then)?);
        }
        let otherwise: Option<Bound> = case
            .else_
            .as_ref()
            .map(|otherwise| self.bind_expression(otherwise))
            .transpose()?;
        let types: Vec<SqlType> = otherwise
            .iter()
            .chain(&results)
            .map(|each| each.sql_type)
            .collect();
        for each in conditions.iter().chain(&results).chain(&otherwise) {
            refuse_set_returning(each, "CASE")?;
        }
        let mut common: SqlType = common_type(&types, "CASE")?;
        if otherwise.is_none()
            && !matches!(common.pg_type, PgType::Array(_))
            && common.domain.take().is_some()
        {
            common.typmod = -1;
        }
        let results: Vec<Bound> = results
            .into_iter()
            .map(|result| self.coerced(result, common))
            .collect::<Result<_, _>>()?;
        let otherwise: Option<Box<Bound>> = otherwise
            .map(|otherwise| self.coerced(otherwise, common).map(Box::new))
            .transpose()?;
        Ok(Bound {
            expr: Expr::Case(conditions.into_iter().zip(results).collect(), otherwise),
            sql_type: common,
        })
    }

    /// A function call: `COALESCE`, `GREATEST`, `LEAST` and `NULLIF` over their arguments' common type, or a function of the catalog, unqualified or in `pg_catalog`, with no `DISTINCT` or other decoration.
    fn bind_function(
        &mut self,
        function: &sqlbabel_syntax::expressions::functions::models::Function,
    ) -> Result<Bound, Unbound> {
        if function.qualified_name.is_empty()
            && !function.quoted
            && function.name.eq_ignore_ascii_case(ROW_CONSTRUCTOR)
        {
            return self.bind_row(&function.args);
        }
        let name: String = match function.qualified_name.as_slice() {
            [] => function.name.to_ascii_lowercase(),
            [schema, name] if schema.name.eq_ignore_ascii_case("pg_catalog") => {
                name.name.to_ascii_lowercase()
            }
            [schema, name]
                if !function.quoted
                    && !function.no_parens
                    && function.name_clause.is_none()
                    && function.on_error.is_none() =>
            {
                let schema: String = match schema.quoted {
                    true => schema.name.clone(),
                    false => schema.name.to_ascii_lowercase(),
                };
                if schema == INFORMATION_SCHEMA && name.name.eq_ignore_ascii_case(PG_EXPANDARRAY) {
                    return self.bind_expand_array(&function.args);
                }
                if schema == INFORMATION_SCHEMA
                    && let Some(modifier) = [TRUE_TYPE_ID, TRUE_TYPE_MODIFIER]
                        .iter()
                        .position(|each| name.name.eq_ignore_ascii_case(each))
                {
                    return self.bind_true_type(&function.args, modifier == 1);
                }
                let args: Vec<Bound> = function
                    .args
                    .iter()
                    .map(|arg| self.bind_expression(arg))
                    .collect::<Result<_, _>>()?;
                return self.external_call(Some(&schema), &name.name.to_ascii_lowercase(), args);
            }
            _ => return Err(Unbound::Unsupported),
        };
        if function.no_parens
            && !function.quoted
            && function.args.is_empty()
            && let Some((_, read)) = REGISTER_FUNCTIONS
                .iter()
                .find(|(register, _)| *register == name)
        {
            return self.external_call(None, read, Vec::new());
        }
        if function.quoted
            || function.no_parens != KEYWORD_FUNCTIONS.contains(&name.as_str())
            || function.name_clause.is_some()
            || function.on_error.is_some()
        {
            return Err(Unbound::Unsupported);
        }
        if let Some(aggregate) = aggregate_function(&name, star_only(&function.args)) {
            return self.bind_aggregate(AggregateCall {
                function: aggregate,
                args: &function.args,
                distinct: function.set_quantifier == SetQuantifier::Distinct,
                filter: None,
                order_by: &[],
            });
        }
        if name == MAKE_INTERVAL {
            return self.bind_make_interval(&function.args);
        }
        if name == UNNEST {
            return self.bind_unnest(&function.args);
        }
        if name == GENERATE_SUBSCRIPTS {
            return self.bind_generate_subscripts(&function.args);
        }
        if name == ARRAY_SUBQUERY {
            return self.bind_array_sublink(&function.args);
        }
        let args: Vec<Bound> = function
            .args
            .iter()
            .map(|arg| self.bind_expression(arg))
            .collect::<Result<_, _>>()?;
        match name.as_str() {
            "nullif" => self.special_function(&name, args, plain(PgType::Unknown)),
            "coalesce" | "greatest" | "least" => {
                let types: Vec<SqlType> = args.iter().map(|arg| arg.sql_type).collect();
                let common: SqlType = common_type(&types, &name.to_ascii_uppercase())?;
                self.special_function(&name, args, common)
            }
            PG_TYPEOF => self.type_of(args),
            _ if let Some(array_call) = self.array_function(&name, &args) => array_call,
            "to_regproc" => self.reg_lookup(ObjectKind::Function, args),
            "to_regclass" => self.reg_lookup(ObjectKind::Relation, args),
            "to_regtype" => self.reg_lookup(ObjectKind::Type, args),
            "to_regnamespace" => self.reg_lookup(ObjectKind::Namespace, args),
            "concat" => self.bind_concat(Op::Concat, args),
            "concat_ws" => self.bind_concat(Op::ConcatWs, args),
            "format" => self.bind_format(args),
            JSON_BUILD_OBJECT => self.json_object(args),
            _ if catalog(&name).is_empty() => self.external_call(None, &name, args),
            _ => self.call(&name, args, false),
        }
    }

    /// `name(args)`, in `schema` when the call names one other than `pg_catalog`, as the catalog function `Relations::function` finds for its arguments' types, each argument coerced to the type it takes; `Unsupported` when it finds none.
    fn external_call(
        &mut self,
        schema: Option<&str>,
        name: &str,
        args: Vec<Bound>,
    ) -> Result<Bound, Unbound> {
        let types: Vec<SqlType> = args.iter().map(|arg| arg.sql_type).collect();
        let function = self
            .relations
            .function(schema, name, &types)
            .ok_or(Unbound::Unsupported)?;
        let takes: Vec<SqlType> = function.takes();
        if takes.len() != args.len() {
            return Err(Unbound::Unsupported);
        }
        let args: Vec<Bound> = args
            .into_iter()
            .zip(takes)
            .map(|(arg, takes)| self.coerced(arg, takes))
            .collect::<Result<_, _>>()?;
        let result: SqlType = function.result();
        Ok(Bound {
            expr: Expr::External(External(function), args),
            sql_type: result,
        })
    }

    /// A call SQLBabel parses as an aggregate, with `DISTINCT`, `FILTER` or `ORDER BY`: an aggregate the engine computes, unqualified or in `pg_catalog`, without other decoration.
    fn bind_aggregate_function(
        &mut self,
        call: &sqlbabel_syntax::expressions::functions::models::AggregateFunction,
    ) -> Result<Bound, Unbound> {
        let name: String = match call.qualified_name.as_slice() {
            [] => call.name.to_ascii_lowercase(),
            [schema, name] if schema.name.eq_ignore_ascii_case("pg_catalog") => {
                name.name.to_ascii_lowercase()
            }
            _ => return Err(Unbound::Unsupported),
        };
        if call.quoted
            || call.limit.is_some()
            || call.ignore_nulls.is_some()
            || call.filter_where_omitted
            || call.export_state
        {
            return Err(Unbound::Unsupported);
        }
        let function =
            aggregate_function(&name, star_only(&call.args)).ok_or(Unbound::Unsupported)?;
        self.bind_aggregate(AggregateCall {
            function,
            args: &call.args,
            distinct: call.set_quantifier == SetQuantifier::Distinct,
            filter: call.filter.as_ref(),
            order_by: &call.order_by,
        })
    }

    /// `make_interval` over `args`, given by position and then by name (`=>`, or `:=`), each it lacks being 0: its parameters `years` to `mins` integers, `secs` a `double precision`.
    fn bind_make_interval(&mut self, args: &[Expression]) -> Result<Bound, Unbound> {
        let mut slots: Vec<Option<Bound>> = vec![None; MAKE_INTERVAL_PARAMETERS.len()];
        let mut named: bool = false;
        for (position, arg) in args.iter().enumerate() {
            let (slot, value): (usize, &Expression) = match arg {
                Expression::NamedArgument(argument)
                    if argument.separator != NamedArgSeparator::Eq && !argument.name.quoted =>
                {
                    named = true;
                    let slot: usize = MAKE_INTERVAL_PARAMETERS
                        .iter()
                        .position(|parameter| argument.name.name.eq_ignore_ascii_case(parameter))
                        .ok_or(Unbound::Unsupported)?;
                    (slot, &argument.value)
                }
                Expression::NamedArgument(_) => return Err(Unbound::Unsupported),
                _ if named || position >= MAKE_INTERVAL_PARAMETERS.len() => {
                    return Err(Unbound::Unsupported);
                }
                _ => (position, arg),
            };
            if slots[slot].is_some() {
                return Err(Unbound::Unsupported);
            }
            slots[slot] = Some(self.bind_expression(value)?);
        }
        let args: Vec<Bound> = slots
            .into_iter()
            .enumerate()
            .map(|(slot, given)| {
                given.unwrap_or_else(|| match slot + 1 == MAKE_INTERVAL_PARAMETERS.len() {
                    true => bound(Expr::Constant(Value::Float8(0.0)), PgType::Float8),
                    false => bound(Expr::Constant(Value::Int4(0)), PgType::Int4),
                })
            })
            .collect();
        self.call(MAKE_INTERVAL, args, false)
    }

    /// `COALESCE`, `GREATEST`, `LEAST` or `NULLIF` over `args` coerced to `common`.
    fn special_function(
        &mut self,
        name: &str,
        args: Vec<Bound>,
        common: SqlType,
    ) -> Result<Bound, Unbound> {
        match (name, args.len()) {
            ("nullif", 2) => {
                let first: SqlType = args[0].sql_type;
                let types: Vec<PgType> = args.iter().map(|arg| arg.sql_type.pg_type).collect();
                let takes: PgType = resolve("=", &types, true)?.args[0];
                let equal: Bound = self.call("=", args, true)?;
                let Expr::Call(_, compared) = &equal.expr else {
                    return Err(Unbound::Unsupported);
                };
                let sql_type: SqlType = SqlType {
                    domain: None,
                    ..match takes {
                        PgType::Bpchar => first,
                        _ => compared[0].sql_type,
                    }
                };
                Ok(Bound {
                    sql_type,
                    expr: Expr::NullIf(Box::new(equal)),
                })
            }
            ("nullif", _) => Err(Unbound::Unsupported),
            (_, 0) => Err(Unbound::Unsupported),
            _ => {
                let args: Vec<Bound> = args
                    .into_iter()
                    .map(|arg| self.coerced(arg, common))
                    .collect::<Result<_, _>>()?;
                let expr: Expr = match name {
                    "coalesce" => {
                        for arg in &args {
                            refuse_set_returning(arg, "COALESCE")?;
                        }
                        Expr::Coalesce(args)
                    }
                    _ if common.pg_type == PgType::Json => return Err(Unbound::Unsupported),
                    _ => Expr::Extreme(name == GREATEST, args),
                };
                Ok(Bound {
                    expr,
                    sql_type: common,
                })
            }
        }
    }

    /// `value` between `low` and `high`, in that order: `value >= low AND value <= high`.
    fn bind_between(
        &mut self,
        value: &Expression,
        low: &Expression,
        high: &Expression,
    ) -> Result<Bound, Unbound> {
        let lower: Bound = self.operator_call(">=", &[value, low])?;
        let upper: Bound = self.operator_call("<=", &[value, high])?;
        Ok(bound(
            Expr::And(Box::new(lower), Box::new(upper)),
            PgType::Bool,
        ))
    }
}

/// Whether `expression` is a subquery, as `op ANY (subquery)` takes it, rather than an array.
fn is_query(expression: &Expression) -> bool {
    match expression {
        Expression::Paren(paren) => is_query(&paren.this),
        Expression::Subquery(_) | Expression::Select(_) | Expression::Union(_) => true,
        _ => false,
    }
}
