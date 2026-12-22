//! `PostgresExprPlanner` and `PostgresTypePlanner`: plan, from a statement's SQL, what PostgreSQL reads differently from DataFusion in the catalog queries drivers send. Each runs once per statement, however often its plan is optimized.

use std::collections::HashMap;
use std::sync::Arc;

use datafusion::arrow::datatypes::{DataType, Field, FieldRef};
use datafusion::common::{DFSchema, Result, ScalarValue, plan_datafusion_err};
use datafusion::functions_nested::expr_fn::array_to_string;
use datafusion::logical_expr::planner::{
    ExprPlanner, PlannerResult, RawBinaryExpr, RawFieldAccessExpr, TypePlanner,
};
use datafusion::logical_expr::{Expr, ExprSchemable, GetFieldAccess, lit};
use datafusion::sql::sqlparser::ast::{BinaryOperator, DataType as SqlType, ObjectNamePart};

use arrow_pg::datatypes::PG_OID_ALIAS_KEY;

use crate::dev::_helpers::postgres::catalog_arrays::is_vector;
use crate::dev::constants::{
    BOOLEAN_FALSE_TEXTS, BOOLEAN_TRUE_TEXTS, NAME_TYPE, OID, OID_ALIASES, PG_CATALOG,
    PG_CATALOG_TYPES, REGPROC,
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
        if !matches!(expr.op, BinaryOperator::Eq | BinaryOperator::NotEq) {
            return Ok(PlannerResult::Original(expr));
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

/// Plans the types PostgreSQL names that DataFusion does not: `name`, the type of its catalog's identifiers, as text, as in Tableau's `'test'::name`; an oid alias such as `regclass` or `regproc` as the 32-bit integer the catalog holds oids as, so `prorettype::regtype` plans; and a built-in type qualified with `pg_catalog`, such as `pg_catalog.int4`, as its type.
#[derive(Debug)]
pub(crate) struct PostgresTypePlanner;

impl TypePlanner for PostgresTypePlanner {
    fn plan_type_field(&self, sql_type: &SqlType) -> Result<Option<FieldRef>> {
        let field = |data_type: DataType| Ok(Some(Arc::new(Field::new("", data_type, true))));
        let parts: &[ObjectNamePart] = match sql_type {
            SqlType::Regclass => return field(DataType::Int32),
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
