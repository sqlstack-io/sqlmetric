//! `PostgresExprPlanner` and `PostgresTypePlanner`: plan, from a statement's SQL, what PostgreSQL reads differently from DataFusion in the catalog queries drivers send. Each runs once per statement, however often its plan is optimized.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::datatypes::{
    DECIMAL128_MAX_PRECISION, DECIMAL256_MAX_PRECISION, DataType, Field, FieldRef, TimeUnit,
};
use datafusion::common::{DFSchema, DataFusionError, Result, ScalarValue, plan_datafusion_err};
use datafusion::functions::datetime::date_part;
use datafusion::functions_nested::expr_fn::array_to_string;
use datafusion::logical_expr::planner::{
    ExprPlanner, PlannerResult, RawBinaryExpr, RawFieldAccessExpr, TypePlanner,
};
use datafusion::logical_expr::{
    BinaryExpr, Cast, Expr, ExprSchemable, GetFieldAccess, Operator, ScalarUDF, Signature,
    Volatility, lit,
};
use datafusion::sql::sqlparser::ast::{
    BinaryOperator, DataType as SqlType, ExactNumberInfo, ObjectNamePart, TimezoneInfo,
};

use arrow_pg::datatypes::PG_OID_ALIAS_KEY;

use crate::dev::_helpers::postgres::catalog_arrays::is_vector;
use crate::dev::_helpers::postgres::date_functions::{JustifyHours, PostgresExtract};
use crate::dev::_helpers::postgres::float_division::NonZero;
use crate::dev::_helpers::postgres::numeric::{
    NumericDivision, NumericMultiplication, exact, refused, unscaled,
};
use crate::dev::constants::{
    BOOLEAN_FALSE_TEXTS, BOOLEAN_TRUE_TEXTS, CHARACTER_REFUSAL_MARKER, CHARACTER_TYPE_KEY,
    CHARACTER_TYPE_MARKER, DECLARED_NUMERIC_KEY, EXTRACT_MICROSECONDS, EXTRACT_UNITS,
    FEATURE_NOT_SUPPORTED, INFORMATION_SCHEMA, INFORMATION_SCHEMA_TYPES, INVALID_PARAMETER_VALUE,
    NAME_TYPE, NUMERIC_TYPE_NAME, OID, OID_ALIASES, PG_CATALOG, PG_CATALOG_TYPES,
    POSTGRES_CAST_TYPES, REGPROC, TIME_STAMP_DOMAIN, UNDEFINED_FUNCTION, UTC,
};

/// Counts a subscript or slice of a vector, such as `indkey[0]`, from 0, as PostgreSQL does, by adding 1 before DataFusion's planner, which counts from 1, plans it; and compares a boolean or vector with text, such as `indisprimary = 't'` or `indkey = '1 2'`, by reading the text as that type, as PostgreSQL reads an untyped literal.
#[derive(Debug)]
pub(crate) struct PostgresExprPlanner;

impl ExprPlanner for PostgresExprPlanner {
    fn plan_field_access(
        &self,
        access: RawFieldAccessExpr,
        schema: &DFSchema,
    ) -> Result<PlannerResult<RawFieldAccessExpr>> {
        let RawFieldAccessExpr { field_access, expr } = access;
        if !is_vector(&expr, schema) {
            return Ok(PlannerResult::Original(RawFieldAccessExpr {
                field_access,
                expr,
            }));
        }
        let field_access: GetFieldAccess = match field_access {
            GetFieldAccess::ListIndex { key } => GetFieldAccess::ListIndex {
                key: Box::new(from_zero(*key, schema)?),
            },
            GetFieldAccess::ListRange {
                start,
                stop,
                stride,
            } => GetFieldAccess::ListRange {
                start: Box::new(from_zero(*start, schema)?),
                stop: Box::new(from_zero(*stop, schema)?),
                stride,
            },
            other => other,
        };
        Ok(PlannerResult::Original(RawFieldAccessExpr {
            field_access,
            expr,
        }))
    }

    fn plan_binary_op(
        &self,
        expr: RawBinaryExpr,
        schema: &DFSchema,
    ) -> Result<PlannerResult<RawBinaryExpr>> {
        match expr.op {
            BinaryOperator::Divide => return divided(expr, schema),
            BinaryOperator::Modulo => return remainder(expr, schema),
            BinaryOperator::Multiply => return multiplied(expr, schema),
            BinaryOperator::Plus | BinaryOperator::Minus => {
                return date_arithmetic(expr, schema);
            }
            BinaryOperator::Eq | BinaryOperator::NotEq => {}
            _ => return Ok(PlannerResult::Original(expr)),
        }
        let RawBinaryExpr { op, left, right } = expr;
        let (left, right) = match (&left, &right) {
            (column, Expr::Placeholder(_)) if is_vector(column, schema) => {
                (array_to_string(left, lit(" ")), right)
            }
            (Expr::Placeholder(_), column) if is_vector(column, schema) => {
                (left, array_to_string(right, lit(" ")))
            }
            _ => match (literal_text(&left), literal_text(&right)) {
                (None, Some(text)) => compared(left, text, schema)?,
                (Some(text), None) => {
                    let (right, left) = compared(right, text, schema)?;
                    (left, right)
                }
                _ => (left, right),
            },
        };
        Ok(PlannerResult::Original(RawBinaryExpr { op, left, right }))
    }

    fn plan_extract(&self, args: Vec<Expr>) -> Result<PlannerResult<Vec<Expr>>> {
        let [field, value] = args.as_slice() else {
            return Ok(PlannerResult::Original(args));
        };
        let Some(unit) = literal_text(field).map(str::to_ascii_lowercase) else {
            return Ok(PlannerResult::Original(args));
        };
        if !EXTRACT_UNITS.contains(&unit.as_str()) {
            return Ok(PlannerResult::Original(args));
        }
        let read: &str = match unit.as_str() {
            "second" | "seconds" | "millisecond" | "milliseconds" | "microsecond"
            | "microseconds" => EXTRACT_MICROSECONDS,
            unit => unit,
        };
        let part: Expr = date_part().call(vec![lit(read), value.clone()]);
        Ok(PlannerResult::Planned(extract().call(vec![
            part,
            lit(unit),
            value.clone(),
        ])))
    }
}

/// `expr`, a `/`, as PostgreSQL divides: a `numeric` by a `numeric` or an integer, or an integer by a `numeric`, with `numeric_div`; a float by `sqlmetric_nonzero` of its divisor, so a division by zero is refused as PostgreSQL refuses it rather than answered as Infinity or NaN, declared volatile, as `float_function` is, so it is not moved out of a guarded join condition; any other, such as two integers, as DataFusion divides. A division of a division's or an `avg`'s result is planned too, and divides at its operands' display scales once `NumericScales` passes them, or is refused by the statement guard where it cannot.
fn divided(expr: RawBinaryExpr, schema: &DFSchema) -> Result<PlannerResult<RawBinaryExpr>> {
    let decimal = |data_type: &DataType| {
        matches!(
            data_type,
            DataType::Decimal128(..) | DataType::Decimal256(..)
        )
    };
    let types: Option<(DataType, DataType)> = operand_types(&expr, schema)?;
    match types {
        Some((left, right))
            if exact(&left) && exact(&right) && (decimal(&left) || decimal(&right)) =>
        {
            Ok(PlannerResult::Planned(
                numeric_division().call(vec![expr.left, expr.right]),
            ))
        }
        Some((left, right)) if left.is_floating() || right.is_floating() => {
            let divisor: Expr = Arc::new(ScalarUDF::new_from_impl(NonZero {
                signature: Signature::any(2, Volatility::Volatile),
            }))
            .call(vec![expr.left.clone(), expr.right]);
            Ok(PlannerResult::Planned(Expr::BinaryExpr(BinaryExpr::new(
                Box::new(expr.left),
                Operator::Divide,
                Box::new(divisor),
            ))))
        }
        _ => Ok(PlannerResult::Original(expr)),
    }
}

/// `expr`, a `%`, as DataFusion takes it, which refuses a remainder by zero with 22012 as PostgreSQL does; refused with PostgreSQL's 42883 when either side is a float, which PostgreSQL has no `%` for.
fn remainder(expr: RawBinaryExpr, schema: &DFSchema) -> Result<PlannerResult<RawBinaryExpr>> {
    match operand_types(&expr, schema)? {
        Some((left, right)) if left.is_floating() || right.is_floating() => Err(refused(
            UNDEFINED_FUNCTION,
            format!(
                "operator does not exist: {} % {}",
                postgres_type_name(&left),
                postgres_type_name(&right)
            ),
        )),
        _ => Ok(PlannerResult::Original(expr)),
    }
}

/// The name PostgreSQL gives the type dev holds as `data_type`, as its errors write it, such as `double precision` for a `Float64`.
pub(crate) fn postgres_type_name(data_type: &DataType) -> String {
    let arrow: String = data_type.to_string();
    match POSTGRES_CAST_TYPES.iter().find(|(name, _)| *name == arrow) {
        Some((_, postgres)) => (*postgres).to_owned(),
        None if matches!(
            data_type,
            DataType::Decimal128(..) | DataType::Decimal256(..)
        ) =>
        {
            NUMERIC_TYPE_NAME.to_owned()
        }
        None => arrow,
    }
}

/// `expr`, a `*`, with `sqlmetric_numeric_mul` when either side is a division's or an `avg`'s result and the other a number DataFusion would read at as many places; any other as DataFusion multiplies.
fn multiplied(expr: RawBinaryExpr, schema: &DFSchema) -> Result<PlannerResult<RawBinaryExpr>> {
    let types: Option<(DataType, DataType)> = operand_types(&expr, schema)?;
    Ok(match types {
        Some((left, right))
            if (unscaled(&left) || unscaled(&right))
                && [&left, &right]
                    .iter()
                    .all(|side: &&DataType| exact(side) || **side == DataType::Null) =>
        {
            PlannerResult::Planned(
                Arc::new(ScalarUDF::new_from_impl(NumericMultiplication {
                    signature: Signature::user_defined(Volatility::Immutable),
                }))
                .call(vec![expr.left, expr.right]),
            )
        }
        _ => PlannerResult::Original(expr),
    })
}

/// `expr`, a `+` or `-`, as PostgreSQL reads it with dates and timestamps: a date and an interval give a timestamp, so the date is read as midnight's timestamp first, and a timestamp less a timestamp gives an interval with its hours past a day carried into days, as `1 day 05:30:00`.
fn date_arithmetic(expr: RawBinaryExpr, schema: &DFSchema) -> Result<PlannerResult<RawBinaryExpr>> {
    let types: Option<(DataType, DataType)> = operand_types(&expr, schema)?;
    let midnight = |date: Expr| {
        Expr::Cast(Cast::new(
            Box::new(date),
            DataType::Timestamp(TimeUnit::Nanosecond, None),
        ))
    };
    let RawBinaryExpr { op, left, right } = expr;
    Ok(match (types, &op) {
        (Some((DataType::Date32 | DataType::Date64, DataType::Interval(_))), _) => {
            PlannerResult::Original(RawBinaryExpr {
                op,
                left: midnight(left),
                right,
            })
        }
        (
            Some((DataType::Interval(_), DataType::Date32 | DataType::Date64)),
            BinaryOperator::Plus,
        ) => PlannerResult::Original(RawBinaryExpr {
            op,
            left,
            right: midnight(right),
        }),
        (Some((DataType::Timestamp(..), DataType::Timestamp(..))), BinaryOperator::Minus) => {
            PlannerResult::Planned(justify_hours().call(vec![Expr::BinaryExpr(BinaryExpr::new(
                Box::new(left),
                Operator::Minus,
                Box::new(right),
            ))]))
        }
        _ => PlannerResult::Original(RawBinaryExpr { op, left, right }),
    })
}

/// The types of `expr`'s operands; none when one reads a column `schema` lacks, an outer query's in a subquery.
fn operand_types(expr: &RawBinaryExpr, schema: &DFSchema) -> Result<Option<(DataType, DataType)>> {
    let typed = |operand: &Expr| match operand.get_type(schema) {
        Ok(data_type) => Ok(Some(data_type)),
        Err(DataFusionError::SchemaError(_, _)) => Ok(None),
        Err(error) => Err(error),
    };
    Ok(typed(&expr.left)?.zip(typed(&expr.right)?))
}

/// `numeric_div`.
fn numeric_division() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(NumericDivision {
        signature: Signature::user_defined(Volatility::Immutable),
    }))
}

/// `sqlmetric_justify_hours`.
fn justify_hours() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(JustifyHours {
        signature: Signature::user_defined(Volatility::Immutable),
    }))
}

/// `extract`.
fn extract() -> Arc<ScalarUDF> {
    Arc::new(ScalarUDF::new_from_impl(PostgresExtract {
        signature: Signature::any(3, Volatility::Immutable),
    }))
}

/// `position`, a position in a vector counting from 0, counting from 1, as DataFusion's lists do.
fn from_zero(position: Expr, schema: &DFSchema) -> Result<Expr> {
    let position_type: DataType = position.get_type(schema)?;
    Ok(position + lit(ScalarValue::new_one(&position_type)?))
}

/// `column` and `text` as PostgreSQL compares them, reading `text` as the column's type: a boolean written as text, such as `'t'`, as that boolean, a vector written as text, such as `'1 02'`, by comparing the vector's text with its integers written as the vector writes them, `1 2`, and an array written as text, such as `'{0}'`, by comparing the array's elements joined by commas likewise. Text that is not a vector's integers is refused, as PostgreSQL refuses it.
fn compared(column: Expr, text: &str, schema: &DFSchema) -> Result<(Expr, Expr)> {
    if is_vector(&column, schema) {
        let element_type: DataType = match column.get_type(schema)? {
            DataType::List(element) => element.data_type().clone(),
            other => other,
        };
        let elements: Vec<String> = text
            .split_whitespace()
            .map(|element: &str| vector_element(element, &element_type, text))
            .collect::<Result<Vec<String>>>()?;
        return Ok((array_to_string(column, lit(" ")), lit(elements.join(" "))));
    }
    if let Ok(DataType::List(element)) = column.get_type(schema)
        && let Some(items) = text
            .trim()
            .strip_prefix('{')
            .and_then(|rest: &str| rest.strip_suffix('}'))
    {
        let elements: Vec<String> = items
            .split(',')
            .map(str::trim)
            .filter(|item: &&str| !item.is_empty())
            .map(|item: &str| match element.data_type() {
                DataType::Utf8 => Ok(item.to_string()),
                element_type => vector_element(item, element_type, text),
            })
            .collect::<Result<Vec<String>>>()?;
        return Ok((array_to_string(column, lit(",")), lit(elements.join(","))));
    }
    let is_boolean: bool = column
        .get_type(schema)
        .is_ok_and(|data_type: DataType| data_type == DataType::Boolean);
    Ok(match boolean(text) {
        Some(value) if is_boolean => (column, lit(value)),
        _ => (column, lit(text.to_string())),
    })
}

/// `element`, one integer of `text`, a vector of `element_type` written as text, as the vector writes it, such as `2` for `02`.
fn vector_element(element: &str, element_type: &DataType, text: &str) -> Result<String> {
    let integer: ScalarValue = ScalarValue::try_from_string(element.to_string(), element_type)
        .map_err(|_| {
            plan_datafusion_err!("invalid input syntax for an array of integers: {text:?}")
        })?;
    Ok(integer.to_string())
}

/// The text `expression` writes, when it is a text literal.
fn literal_text(expression: &Expr) -> Option<&str> {
    match expression {
        Expr::Literal(
            ScalarValue::Utf8(Some(text))
            | ScalarValue::Utf8View(Some(text))
            | ScalarValue::LargeUtf8(Some(text)),
            _,
        ) => Some(text.as_str()),
        _ => None,
    }
}

/// The boolean PostgreSQL reads `text` as, such as `'t'` or `'false'`: the one word `text` begins, so `'o'`, which begins both `on` and `off`, is none.
fn boolean(text: &str) -> Option<bool> {
    let text: String = text.trim().to_ascii_lowercase();
    let mut words = BOOLEAN_TRUE_TEXTS
        .iter()
        .map(|word| (word, true))
        .chain(BOOLEAN_FALSE_TEXTS.iter().map(|word| (word, false)))
        .filter(|(word, _)| !text.is_empty() && word.starts_with(text.as_str()));
    match (words.next(), words.next()) {
        (Some((_, value)), None) => Some(value),
        _ => None,
    }
}

/// Plans the types PostgreSQL names that DataFusion plans otherwise: `timestamptz` as a timestamp in UTC, which DataFusion plans without a time zone,; and the types PostgreSQL names that DataFusion does not: `name`, the type of its catalog's identifiers, as text, as in Tableau's `'test'::name`; an oid alias such as `regclass` or `regproc` as the 32-bit integer the catalog holds oids as, so `prorettype::regtype` plans; and a built-in type qualified with `pg_catalog`, such as `pg_catalog.int4`, as its type; `CHARACTER_TYPE_MARKER` as text marked with the type it stands for; and `CHARACTER_REFUSAL_MARKER` refused with its SQLSTATE and reason.
#[derive(Debug)]
pub(crate) struct PostgresTypePlanner;

impl TypePlanner for PostgresTypePlanner {
    fn plan_type_field(&self, sql_type: &SqlType) -> Result<Option<FieldRef>> {
        let field = |data_type: DataType| Ok(Some(Arc::new(Field::new("", data_type, true))));
        let parts: &[ObjectNamePart] = match sql_type {
            SqlType::Regclass => return field(DataType::Int32),
            SqlType::Timestamp(precision, TimezoneInfo::Tz | TimezoneInfo::WithTimeZone) => {
                let unit: TimeUnit = match precision {
                    None | Some(9) => TimeUnit::Nanosecond,
                    Some(6) => TimeUnit::Microsecond,
                    Some(3) => TimeUnit::Millisecond,
                    Some(0) => TimeUnit::Second,
                    Some(_) => return Ok(None),
                };
                return field(DataType::Timestamp(unit, Some(UTC.into())));
            }
            SqlType::Numeric(info) | SqlType::Decimal(info) => {
                let (precision, scale): (u64, i64) = match info {
                    ExactNumberInfo::PrecisionAndScale(precision, scale) => (*precision, *scale),
                    ExactNumberInfo::Precision(precision) => (*precision, 0),
                    ExactNumberInfo::None => return Ok(None),
                };
                let data_type: DataType = match (u8::try_from(precision), i8::try_from(scale)) {
                    (Ok(precision), Ok(scale))
                        if precision > 0 && scale.unsigned_abs() <= precision =>
                    {
                        match precision <= DECIMAL128_MAX_PRECISION {
                            true => DataType::Decimal128(precision, scale),
                            false if precision <= DECIMAL256_MAX_PRECISION => {
                                DataType::Decimal256(precision, scale)
                            }
                            false => return Ok(None),
                        }
                    }
                    _ => return Ok(None),
                };
                let marked: HashMap<String, String> =
                    HashMap::from([(DECLARED_NUMERIC_KEY.to_string(), String::new())]);
                return Ok(Some(Arc::new(
                    Field::new("", data_type, true).with_metadata(marked),
                )));
            }
            SqlType::Custom(name, arguments)
                if name.0.len() == 1 && name.to_string() == CHARACTER_REFUSAL_MARKER =>
            {
                let code: &'static str = [FEATURE_NOT_SUPPORTED, INVALID_PARAMETER_VALUE]
                    .into_iter()
                    .find(|known: &&str| arguments.first().is_some_and(|code| code == known))
                    .unwrap_or(FEATURE_NOT_SUPPORTED);
                return Err(refused(code, arguments.get(1).cloned().unwrap_or_default()));
            }
            SqlType::Custom(name, arguments)
                if name.0.len() == 1 && name.to_string() == CHARACTER_TYPE_MARKER =>
            {
                let marked: HashMap<String, String> =
                    HashMap::from([(CHARACTER_TYPE_KEY.to_string(), arguments.join(":"))]);
                return Ok(Some(Arc::new(
                    Field::new("", DataType::Utf8, true).with_metadata(marked),
                )));
            }
            SqlType::Custom(name, arguments) if arguments.is_empty() => name.0.as_slice(),
            _ => return Ok(None),
        };
        let names: Vec<&str> = parts
            .iter()
            .filter_map(|part: &ObjectNamePart| match part {
                ObjectNamePart::Identifier(identifier) => Some(identifier.value.as_str()),
                _ => None,
            })
            .collect();
        if let [schema, type_name] = names.as_slice()
            && schema.eq_ignore_ascii_case(INFORMATION_SCHEMA)
        {
            if type_name.eq_ignore_ascii_case(TIME_STAMP_DOMAIN) {
                return Err(refused(
                    FEATURE_NOT_SUPPORTED,
                    format!(
                        "sqlmetric dev does not hold {INFORMATION_SCHEMA}.{TIME_STAMP_DOMAIN}, a timestamp with time zone to hundredths of a second"
                    ),
                ));
            }
            return match INFORMATION_SCHEMA_TYPES
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(type_name))
            {
                Some((_, data_type)) => field(data_type.clone()),
                None => Ok(None),
            };
        }
        let type_name: String = match names.as_slice() {
            [type_name] => type_name.to_ascii_lowercase(),
            [schema, type_name] if schema.eq_ignore_ascii_case(PG_CATALOG) => {
                type_name.to_ascii_lowercase()
            }
            _ => return Ok(None),
        };
        if type_name == NAME_TYPE {
            return field(DataType::Utf8);
        }
        if type_name == REGPROC || type_name == OID {
            let marked: HashMap<String, String> =
                HashMap::from([(PG_OID_ALIAS_KEY.to_string(), type_name)]);
            return Ok(Some(Arc::new(
                Field::new("", DataType::Int32, true).with_metadata(marked),
            )));
        }
        if OID_ALIASES.contains(&type_name.as_str()) {
            return field(DataType::Int32);
        }
        if names.len() == 1 {
            return Ok(None);
        }
        match PG_CATALOG_TYPES
            .iter()
            .find(|(name, _)| *name == type_name.as_str())
        {
            Some((_, data_type)) => field(data_type.clone()),
            None => Ok(None),
        }
    }
}
