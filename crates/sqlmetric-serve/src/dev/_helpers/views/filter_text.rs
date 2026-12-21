//! A `WHERE` condition over a view's dimensions as the core's filter text, from a fixed grammar.

use datafusion::arrow::datatypes::DataType;
use datafusion::common::ScalarValue;
use datafusion::logical_expr::expr::InList;
use datafusion::logical_expr::{Between, BinaryExpr, Cast, Expr, Like, Operator, TryCast};

use crate::dev::_helpers::views::view_table::ViewTable;

/// `condition` as filter text over `view`'s dimensions, such as `(orders.channel = 'web')`; fails naming what it reads that is no dimension or what the grammar lacks. Columns, literals, comparisons, `AND`, `OR`, `NOT`, arithmetic, `IS [NOT] NULL`, `BETWEEN`, `IN` lists, `LIKE` and casts are written; anything else, such as a function call, is refused.
pub(crate) fn filter_text(condition: &Expr, view: &ViewTable) -> Result<String, String> {
    let text = |expression: &Expr| filter_text(expression, view);
    match condition {
        Expr::Alias(alias) => text(&alias.expr),
        Expr::Column(column) if view.is_metric(&column.name) => Err(format!(
            "metric \"{}\" of semantic view \"{}\" can be read only through SUM, MIN or MAX in the select list, not in WHERE",
            column.name, view.name
        )),
        Expr::Column(column) if view.is_dimension(&column.name) => Ok(column.name.clone()),
        Expr::Column(column) => Err(format!(
            "view \"{}\" has no column \"{}\"",
            view.name, column.name
        )),
        Expr::Literal(value, _) => literal(value),
        Expr::BinaryExpr(BinaryExpr { left, op, right }) => Ok(format!(
            "({} {} {})",
            text(left)?,
            operator(*op)?,
            text(right)?
        )),
        Expr::Not(inner) => Ok(format!("(NOT {})", text(inner)?)),
        Expr::Negative(inner) => Ok(format!("(-{})", text(inner)?)),
        Expr::IsNull(inner) => Ok(format!("({} IS NULL)", text(inner)?)),
        Expr::IsNotNull(inner) => Ok(format!("({} IS NOT NULL)", text(inner)?)),
        Expr::IsTrue(inner) => Ok(format!("({} IS TRUE)", text(inner)?)),
        Expr::IsFalse(inner) => Ok(format!("({} IS FALSE)", text(inner)?)),
        Expr::IsNotTrue(inner) => Ok(format!("({} IS NOT TRUE)", text(inner)?)),
        Expr::IsNotFalse(inner) => Ok(format!("({} IS NOT FALSE)", text(inner)?)),
        Expr::Between(Between {
            expr,
            negated,
            low,
            high,
        }) => Ok(format!(
            "({} {}BETWEEN {} AND {})",
            text(expr)?,
            not(*negated),
            text(low)?,
            text(high)?
        )),
        Expr::InList(InList {
            expr,
            list,
            negated,
        }) => Ok(format!(
            "({} {}IN ({}))",
            text(expr)?,
            not(*negated),
            list.iter()
                .map(text)
                .collect::<Result<Vec<_>, _>>()?
                .join(", ")
        )),
        Expr::Like(Like {
            negated,
            expr,
            pattern,
            escape_char,
            case_insensitive,
        }) => Ok(format!(
            "({} {}{} {} ESCAPE {})",
            text(expr)?,
            not(*negated),
            if *case_insensitive { "ILIKE" } else { "LIKE" },
            text(pattern)?,
            quoted(&escape_char.unwrap_or('\\').to_string())
        )),
        Expr::Cast(Cast { expr, field }) => Ok(format!(
            "CAST({} AS {})",
            text(expr)?,
            type_name(field.data_type())?
        )),
        Expr::TryCast(TryCast { expr, field }) => Ok(format!(
            "TRY_CAST({} AS {})",
            text(expr)?,
            type_name(field.data_type())?
        )),
        other => Err(format!(
            "a WHERE condition on a semantic view takes columns, literals, comparisons and casts; {} is not supported",
            other.variant_name()
        )),
    }
}

/// `NOT ` when `negated`.
fn not(negated: bool) -> &'static str {
    if negated { "NOT " } else { "" }
}

/// The SQL of a comparison, logical or arithmetic operator. Division is refused: DataFusion truncates integer division where DuckDB does not, so the rows would differ.
fn operator(op: Operator) -> Result<&'static str, String> {
    Ok(match op {
        Operator::Eq => "=",
        Operator::NotEq => "<>",
        Operator::Lt => "<",
        Operator::LtEq => "<=",
        Operator::Gt => ">",
        Operator::GtEq => ">=",
        Operator::And => "AND",
        Operator::Or => "OR",
        Operator::Plus => "+",
        Operator::Minus => "-",
        Operator::Multiply => "*",
        Operator::Modulo => "%",
        Operator::IsDistinctFrom => "IS DISTINCT FROM",
        Operator::IsNotDistinctFrom => "IS NOT DISTINCT FROM",
        other => return Err(format!("the operator {other} is not supported in WHERE")),
    })
}

/// A literal as DuckDB SQL: text quoted, dates and timestamps typed.
fn literal(value: &ScalarValue) -> Result<String, String> {
    if value.is_null() {
        return Ok("NULL".to_owned());
    }
    let as_text = || -> Result<String, String> {
        match value.cast_to(&DataType::Utf8) {
            Ok(ScalarValue::Utf8(Some(text))) => Ok(text),
            _ => Err(format!("the literal {value} is not supported")),
        }
    };
    match value {
        ScalarValue::Boolean(Some(flag)) => Ok(if *flag { "TRUE" } else { "FALSE" }.to_owned()),
        ScalarValue::Utf8(Some(text))
        | ScalarValue::LargeUtf8(Some(text))
        | ScalarValue::Utf8View(Some(text)) => Ok(quoted(text)),
        ScalarValue::Float32(Some(number)) if !number.is_finite() => {
            Err(format!("the literal {value} is not supported"))
        }
        ScalarValue::Float64(Some(number)) if !number.is_finite() => {
            Err(format!("the literal {value} is not supported"))
        }
        ScalarValue::Int8(_)
        | ScalarValue::Int16(_)
        | ScalarValue::Int32(_)
        | ScalarValue::Int64(_)
        | ScalarValue::UInt8(_)
        | ScalarValue::UInt16(_)
        | ScalarValue::UInt32(_)
        | ScalarValue::UInt64(_)
        | ScalarValue::Float32(_)
        | ScalarValue::Float64(_)
        | ScalarValue::Decimal128(..) => as_text(),
        ScalarValue::Date32(_) => Ok(format!("DATE {}", quoted(&as_text()?))),
        ScalarValue::TimestampSecond(_, zone)
        | ScalarValue::TimestampMillisecond(_, zone)
        | ScalarValue::TimestampMicrosecond(_, zone)
        | ScalarValue::TimestampNanosecond(_, zone) => Ok(format!(
            "{} {}",
            if zone.is_some() {
                "TIMESTAMPTZ"
            } else {
                "TIMESTAMP"
            },
            quoted(&as_text()?)
        )),
        _ => Err(format!("the literal {value} is not supported")),
    }
}

/// `text` as a SQL string literal.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// The DuckDB name of a type a cast in `WHERE` names.
fn type_name(data_type: &DataType) -> Result<String, String> {
    Ok(match data_type {
        DataType::Boolean => "BOOLEAN".to_owned(),
        DataType::Int8 => "TINYINT".to_owned(),
        DataType::Int16 => "SMALLINT".to_owned(),
        DataType::Int32 => "INTEGER".to_owned(),
        DataType::Int64 => "BIGINT".to_owned(),
        DataType::UInt8 => "UTINYINT".to_owned(),
        DataType::UInt16 => "USMALLINT".to_owned(),
        DataType::UInt32 => "UINTEGER".to_owned(),
        DataType::UInt64 => "UBIGINT".to_owned(),
        DataType::Float32 => "FLOAT".to_owned(),
        DataType::Float64 => "DOUBLE".to_owned(),
        DataType::Utf8 | DataType::LargeUtf8 | DataType::Utf8View => "VARCHAR".to_owned(),
        DataType::Date32 => "DATE".to_owned(),
        DataType::Timestamp(_, None) => "TIMESTAMP".to_owned(),
        DataType::Timestamp(_, Some(_)) => "TIMESTAMPTZ".to_owned(),
        DataType::Decimal128(precision, scale) => format!("DECIMAL({precision}, {scale})"),
        other => return Err(format!("a cast to {other} is not supported in WHERE")),
    })
}
